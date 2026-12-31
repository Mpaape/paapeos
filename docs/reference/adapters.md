# Adapters reference

Every kind of service paapeOS can read, what it reads, and the keys each one accepts. The same list, as data, is at `GET /api/v1/adapters` and `paaped --adapters`. How services, adapters and capabilities fit together is in [Services and adapters](../explanation/services-and-adapters.md).

Every service takes the common keys `id`, `adapter`, `name`, `url`, `token_file`, `runs_on`, `category`, `place` and `health_path` (see [the configuration reference](configuration.md#services)). The tables below say, per adapter, whether `url` and `token_file` are used, and which `[services.options]` keys exist. An option an adapter does not know is an error that names the service.

In some adapters `url` is an API or metrics endpoint, not a page for people: `node-list`, `kubernetes`, `docker`, `libvirt`, `openai`, `github`, `oci`, `nuget`, `matrix`, `folder`, `smb`, `headscale`, `tailscale`, `cert-manager`, `certificate-files`, `acme`, `newpipe`, `traefik`, `caddy` and `cloudflared`. Their icon opens their page in paapeOS, and `url` is asked only to know whether they answer. A service that only reports certificates has no icon of its own in the tools: it stands in Settings, Certificates, with its issuers' state.

## Summary

| Adapter | Capabilities | `url` | `token_file` | Options | Accounts |
|---|---|---|---|---|---|
| `prometheus` | machines (also pools and disks), bandwidth | required | optional, sent as `Authorization: Bearer` | – | none |
| `truenas` | machines (also pools and disks), alerts | required, `https://` only | **required**, a user's API key (sent in the sign-in message) | `username` (required), `ca_file` | own |
| `alertmanager` | alerts | required | optional, bearer | `filter`, `ignore` | none |
| `gatus` | checks | required | optional, bearer | – | none |
| `uptime-kuma` | checks | required | **required**, the password of HTTP Basic (an API key) | `username` | shared |
| `node-list` | machines (also pools) | – | refused | `nodes` (required) | none |
| `kubernetes` | cluster, volumes, routes | optional (in-cluster address) | optional (in-cluster service account token) | `ca_file`, `discover_ingresses`, `endpoints`, `longhorn` | unknown |
| `docker` | cluster (read only) | required | optional, bearer | – | none |
| `proxmox` | cluster (read only), machines | required | **required**, `Authorization: PVEAPIToken=` | `ca_file`, `machines` | own |
| `libvirt` | machines, cluster (read only) | optional (`tls://host[:16514]`; without it, this machine's socket) | refused | `uri`, `socket`, `ca_file`, `cert_file`, `key_file` | shared |
| `cert-manager` | certificates | optional (in-cluster address) | optional (in-cluster service account token) | `ca_file`, `authority_file`, `authority_config_map` | shared |
| `certificate-files` | certificates | – | refused | `authority_file` (required), `issued_dir` | shared |
| `acme` | certificates (obtains and renews one) | with `dns = "acme-dns"` only: that server | **required**, what writes the DNS record: the TSIG secret, the API token or the acme-dns password | `names` (required), `agree_terms` (required), `state_dir` (required), `resolver` (required), `dns` (required), `directory`, `contact`, and those of the `dns` chosen | shared |
| `traefik` | routes | required | optional, bearer, or the password (with `username`), HTTP Basic | `addresses`, `sees_clients`, `dynamic_dir`, `username` | none |
| `caddy` | routes | required | optional, bearer, or the password (with `username`), HTTP Basic | `addresses`, `sees_clients`, `username` | none |
| `cloudflared` | routes (read only) | required | refused | `machine` | none |
| `frp` | routes (read only) | required | optional, the password (with `username`), HTTP Basic | `username`, `machine` | shared |
| `vaultwarden` | vault | required | refused | – | own |
| `openai` | models | required | optional, bearer (API key) | – | unknown |
| `hf-hub` | models | optional (`https://huggingface.co`) | optional, bearer | `author` | unknown |
| `hangar` | models (and its download queue) | required | optional, bearer | – | unknown |
| `forgejo` | code, projects, packages | required | optional, `Authorization: token` | `repositories`, `decision_label`, `packages`, `distribution`, `component`, `rpm_group`, `public_url`, `limit_gb`, `warn_percent` | own |
| `github` | projects | optional (`https://api.github.com`) | optional, `Authorization: Bearer` | `repositories` (required), `decision_label` | own |
| `oci` | packages | required | optional, the password of HTTP Basic (with `username`), or `user:password`, or a bearer token | `images`, `username`, `public_url`, `limit_gb`, `warn_percent` | unknown |
| `nuget` | packages | required | optional, the password or key of HTTP Basic (needs `username`) | `names`, `username`, `public_url`, `limit_gb`, `warn_percent` | unknown |
| `plex` | media | required | **required**, `X-Plex-Token` | `player_url`, `player_apps`, `public_url` | own |
| `jellyfin` | media | required | **required**, `Authorization: MediaBrowser Token` (an API key) | `user`, `player_apps`, `public_url` | own |
| `sonarr` | downloads, wanted | required | **required**, `X-Api-Key` | – | shared |
| `radarr` | downloads, wanted | required | **required**, `X-Api-Key` | – | shared |
| `qbittorrent` | downloads | required | optional, the password (needs `username`) | `username` | shared |
| `seerr` | requests | required | **required**, `X-Api-Key` | – | own |
| `prowlarr` | indexers | required | **required**, `X-Api-Key` | – | shared |
| `bazarr` | subtitles | required | **required**, `X-API-KEY` | – | none |
| `speedtest-tracker` | speed_tests | required | **required**, `Authorization: Bearer` (an API token with `results:read`) | – | own |
| `firefly-iii` | finance (sensitive) | required | **required**, `Authorization: Bearer` (a Personal Access Token) | – | own |
| `wger` | fitness (sensitive) | required | **required**, `Authorization: Token` (a permanent API key) | – | own |
| `kavita` | reading | required | **required**, `x-api-key` (the user's auth key) | – | own |
| `miniflux` | news | required | **required**, `X-Auth-Token` (an API key) | – | own |
| `home-assistant` | home | required | **required**, `Authorization: Bearer` (a long-lived access token) | – | own |
| `matrix` | messages | required (the homeserver) | **required**, `Authorization: Bearer` (the person's access token) | `person` (required) | own |
| `romm` | games | required | **required**, `Authorization: Bearer` (a client API token) | `public_url` | own |
| `sunshine` | gaming-computers | required | optional, the password of its web page (needs `username`), HTTP Basic | `mac`, `broadcast`, `apps`, `wake_seconds`, `username`, `admin_url`, `certificate_file` | shared |
| `gbs-control` | consoles | required, a private address over `http` | refused (it has no sign-in) | `consoles` (required), `socket_port` | none |
| `immich` | photos | required | **required**, `x-api-key` (the person's own API key) | `person` (required) | own |
| `comfyui` | images | required | refused (ComfyUI has none) | – | none |
| `folder` | files | none | refused | `path` (required), `person` or `readers`, `writers`, `agents` | shared |
| `smb` | files | required (`smb://server[:port]/share[/folder]`) | **required**, the account's password | `user` (required), `domain`, `encryption`, `person` or `readers`, `writers`, `agents` | own |
| `adguard-home` | dns_filter | required | optional, the password (needs `username`), HTTP Basic | `username` | shared |
| `pihole` | dns_filter | required | optional, the password or an application password | – | shared |
| `headscale` | access | required | **required**, bearer (API key) | `user`, `public_url` | unknown |
| `wg-easy` | access | required | **required**, the password (with `username`), HTTP Basic | `username`, `endpoint` | own |
| `tailscale` | access (read only) | optional (`https://api.tailscale.com/api/v2`) | **required**, bearer (an API access token, or an OAuth client's secret with `oauth_client_id`) | `tailnet`, `oauth_client_id` | own |
| `opnsense` | firewall (read only) | required | **required**, the API key and secret, HTTP Basic | `outside` | own |
| `newpipe` | video-links | none needed | refused | – | shared |
| `web` | – | required | refused | – | unknown |

"Accounts" says whether the product itself tells people apart, from its own documentation and as it comes. A rule of `[access]` decides who sees the service in paapeOS; it never closes the service's own address:

- `own`: the product has accounts of its own, so people can sign in separately there. In `wg-easy`, accounts created through a provider are all administrators.
- `shared`: it does not tell people apart. It has one login (AdGuard Home takes more in its file, all with the same powers; libvirt gives the same to every certificate it accepts, unless it is set up otherwise), or one that answers who asks without a sign-in (`sunshine`, whose streaming clients are paired one by one with the computer, not with a person), or no address of its own at all (`folder`, `certificate-files`, `cert-manager`, and `newpipe`, an application on a person's device). frp's web server has one login too. paapeOS reads it with one credential, or nothing at all, and shows only what is granted.
- `none`: as it comes, it asks nobody to sign in, so anyone who reaches the address gets in. Prometheus, Alertmanager, Gatus, Bazarr, Traefik's API and `node_exporter` can be told to ask for a login, and Caddy's admin API needs something in front of it that asks; ComfyUI, `gbs-control` and `cloudflared`'s metrics server have none; whoever reaches a Docker Engine controls its machine.
- `unknown`: not known. `openai`, `hf-hub` and `web` talk to several products, which differ; for `hangar` it could not be confirmed; [Kubernetes keeps no accounts of people](https://kubernetes.io/docs/reference/access-authn-authz/authentication/), who signs in is what the cluster was set up with; a [Headscale user](https://headscale.net/stable/ref/registration/) owns devices and signs in nowhere, but at an identity provider to add one.

Some products with accounts of their own can take the name of who asks from a header the reverse proxy sends, so that a person [signed in to paapeOS](../how-to/put-apps-behind-the-same-provider.md#way-2-forward-authentication-at-the-reverse-proxy) is not asked again (`identity_headers`, `Remote-User`). Only these were read in the product's own documentation; of the others nothing is said:

- `firefly-iii`: `AUTHENTICATION_GUARD=remote_user_guard`, with the header in `AUTHENTICATION_GUARD_HEADER`. It checks nothing about it ([authentication](https://docs.firefly-iii.org/how-to/firefly-iii/advanced/authentication/)).
- `forgejo`: `ENABLE_REVERSE_PROXY_AUTHENTICATION`, with the header in `REVERSE_PROXY_AUTHENTICATION_USER`, by itself `X-WEBAUTH-USER` ([configuration](https://forgejo.org/docs/latest/admin/config-cheat-sheet/)).
- `miniflux`: `AUTH_PROXY_HEADER`, with the proxy's network in `TRUSTED_REVERSE_PROXY_NETWORKS` ([configuration](https://github.com/miniflux/v2/blob/main/docs/configuration.md)).

A product told to believe such a header believes whoever reaches it: the proxy alone must.

"Refused" means a service of that adapter with a `token_file` does not start: paapeOS never ignores a token in silence. A token file is read on every request, so a rotated token is picked up without a restart; its content never appears in logs or errors.

### What every adapter shares

- **Timeouts.** `[http] timeout_seconds` (5) limits each request; each screen section also has its own limit, so one slow service never holds a page.
- **TLS.** Certificates are checked against the built-in web roots, plus `[http] extra_ca_files`. There is no switch to turn verification off.
- **Redirects.** Followed only to the same scheme, host and port, so a token in a header does not reach another host or another service of the same machine. A redirect that is not followed is an error that says so: a service that redirects `http` to `https` is given its `https` address. `gbs-control` follows none.
- **Errors.** HTTP 401 and 403 are `unauthorized`, 404 and 410 `not_found`, timeouts `timeout`. A body without the list an API must return (`data`, `items`, `records`, `MediaContainer`) is `invalid`, never an empty list.
- **Paging.** Lists are read page by page up to a fixed number of pages (below), so a large installation is not cut at the first page and a wrong filter cannot make paapeOS read a whole public service.

## prometheus

Machines and filesystems from `node_exporter`, current interface throughput, and storage pools and disks when their metrics are there.

| | |
|---|---|
| Reads | `GET /api/v1/query` (instant queries) |
| Machines | `node_uname_info`, `up`, `node_cpu_seconds_total`, `node_memory_*`, `node_filesystem_*` |
| Bandwidth | `rate(node_network_receive_bytes_total{device!="lo"}[5m])`, `rate(node_network_transmit_bytes_total{device!="lo"}[5m])` and `node_network_up{device!="lo"}`; bytes per second per machine and interface, with a total only when all reported interfaces have that rate and their sum fits |
| Pools | `node_zfs_zpool_state` (`node_exporter`, ZFS collector) or `zfs_pool_health`, `zfs_pool_size_bytes`, `zfs_pool_free_bytes` (`zfs_exporter`) |
| Disks | `smartctl_device`, `smartctl_device_smart_status`, `smartctl_device_temperature`, `smartctl_device_capacity_bytes`, `smartctl_device_power_on_seconds`, `smartctl_device_attribute` (`smartctl_exporter`), or `smartmon_*` (the `smartmon` text-file collector), with `node_textfile_mtime_seconds` of its file: a report older than two hours says its age |
| Backups | `kube_cronjob_status_last_successful_time` (`kube-state-metrics`), when it is there: the last successful run of each backup CronJob |
| Without them | No pool or disk metric: the Storage screen leaves those blocks out |

A pool that is not `online` and a disk whose SMART check failed (down), or that has reallocated sectors (degraded), appear under "needs attention" on the overview. A disk above 50 °C is marked on the Storage screen, above 55 °C it needs attention, and above 60 °C it is a failure. Pending sectors, which the disk could not read once and will try again, are said on the line of the disk with since when they are that many; they need attention only while their number grew within the last day, or on a machine whose pool is not `online`.

## truenas

The machine, pools, disks, temperatures and alerts of a TrueNAS 25.04 or newer, read only. TrueNAS removed its REST API in 26, so this speaks JSON-RPC 2.0 over a WebSocket. **It has not been tried against a real TrueNAS**: it is tested against a local server that answers as the API's documentation and source say.

| | |
|---|---|
| `url` | The NAS, `https://` only: it revokes an API key sent without TLS, so `http://` does not start |
| `username` | Required: the user the API key belongs to |
| `token_file` | That user's API key |
| `ca_file` | CA of the certificate of the NAS, besides the web roots and `[http] extra_ca_files`. The certificate must name the host of `url` |
| Reads | `auth.login_ex` (`API_KEY_PLAIN`), then `system.info`, `pool.query`, `disk.query`, `disk.temperatures` and `alert.list`, on `wss://host/api/current`; one connection per reading, at most 4 MiB per message |
| Machine | Host name and size of the memory. No processor or memory use: `system.info` does not say |
| Pools | Name, state (`online`, `degraded`, `faulted`...), size and free space. A pool the NAS calls unhealthy while `ONLINE` raises an alert of its own |
| Disks | Device, model, capacity and temperature. No SMART result: `disk.query` does not say |
| Alerts | Those not dismissed, `WARNING` and above (`ALERT` and `EMERGENCY` show as `critical`); the text of the alert's class with its arguments, never the HTML form |
| Filesystems | None: datasets are not read |

TrueNAS takes 20 sign-ins a minute from one address, and refuses all until the minute ends.

Create a user for paapeOS with the role **Read-Only Administrator** (`READONLY_ADMIN`), which covers every reading, and an API key for it. With narrower roles a reading the user may not do fails alone: `POOL_READ` (pools), `DISK_READ` (disks), `REPORTING_READ` (temperatures; without it the disks show without them), `ALERT_LIST_READ` (alerts). The machine itself needs `READONLY_ADMIN`; without it pools and disks are named by the host of `url`.

The question of whether the service answers (`health_path`) trusts `[http] extra_ca_files`, not `ca_file`: with a private CA, list it there too.

## alertmanager

| | |
|---|---|
| Reads | `GET /api/v2/alerts?active=true&silenced=false&inhibited=false` |
| `filter` | List of matchers passed to the API, e.g. `['severity=~"warning\|critical"']`. Only matching alerts are shown. Default: none |
| `ignore` | Alert names never shown. Default: `["Watchdog", "InfoInhibitor"]` (the always-firing alerts of kube-prometheus-stack). Set `[]` to show everything |

## gatus

| | |
|---|---|
| Reads | `GET /api/v1/endpoints/statuses`; the newest result of each endpoint counts |

## uptime-kuma

The monitors of an Uptime Kuma, as health checks. It has no REST API: its Prometheus page is read. What was tried against the product is [in the table](#tried-against-live-products).

| | |
|---|---|
| Reads | `GET /metrics`: `monitor_status` and `monitor_response_time`, joined by `monitor_id` (before 2.0, by the monitor's name and type) |
| `token_file` | An API key (Settings, API Keys), sent as the password of HTTP Basic with an empty user |
| `username` | Default: empty. While no API key was ever created, Uptime Kuma takes the login instead: put the user here and its password in `token_file` |
| Verdicts | `1` is healthy and `0` is not. A monitor that is pending (`2`) or under maintenance (`3`) has no verdict and is left out |
| Versions | Tried on Uptime Kuma 2.5.13 |
| Uptime Kuma 3 | `/metrics` answers 404 until the Prometheus setting is switched on |

The address a monitor watches (`monitor_url`) is never kept nor logged: it can hold credentials. A check has no group and no time of its last run, which the page does not give. Uptime Kuma limits how often the page may be asked (60 times a minute).

## node-list

Machines from a list in the configuration, for a house with no Kubernetes and no Prometheus. What was tried against a real `node_exporter` is [in the table](#tried-against-live-products).

```toml
[[services]]
id = "nodes"
adapter = "node-list"
[services.options]
nodes = ["nas=http://192.0.2.11:9100", "printer=tcp://192.0.2.20:631"]
```

| | |
|---|---|
| `nodes` | From 1 to 64 entries of the form `name=address`, each name and address once, with no user or password |
| `http://`, `https://` | A `node_exporter`, read directly: `GET <address>/metrics` |
| `tcp://host:port` | Only asked whether the port answers |
| Machines | Named as in the list. `node_cpu_seconds_total`, `node_memory_MemTotal_bytes`, `node_memory_MemAvailable_bytes`, `node_filesystem_size_bytes`, `node_filesystem_avail_bytes` |
| Pools | `node_zfs_zpool_state`, when the exporter has the ZFS collector |
| Versions | Tried on `node_exporter` 1.13.1 |

The machines are read together. One that does not answer, or answers with something that is not a `node_exporter`'s page, is shown as down; the others are not affected. The server's log says why, with the machine's name and not its address, once for each reason and again after the machine answered. Processor use is counted between two readings, so the first one after a start has none. No history is kept, and interface throughput and disk reports are read only through `prometheus`. A machine that is also read through Prometheus shows twice.

## kubernetes

Nodes, workloads, scheduled jobs, storage claims, load balancers and ingresses of a cluster; Longhorn volumes; rolling restarts.

| | |
|---|---|
| `url` | API server. Default: `https://kubernetes.default.svc` (inside the cluster) |
| `token_file` | Bearer token. Default: the pod's service account token |
| `ca_file` | CA of the API server. Default: the pod's service account CA inside the cluster; the web roots with an explicit `url` |
| `discover_ingresses` | List every Ingress host as an app. Default: `true` |
| `endpoints` | Read the endpoint slices, where a service without a selector says the address it sends to. Grant `list` on `endpointslices` first (a commented rule of `deploy/kubernetes/paapeos.yaml`). Default: `false`, and the machine of such a service is not known |
| `longhorn` | Read Longhorn volumes (`longhorn.io/v1beta2`) for the Storage screen. Default: `false` |
| Paging | `limit=500` and `continue`, at most 50 pages per list |

| Resource | API | Shown in |
|---|---|---|
| nodes | `/api/v1/nodes` | Infra |
| deployments, statefulsets, daemonsets | `/apis/apps/v1/...` | Infra (workloads), Agents |
| pods, replicasets; pods of the metrics server | `/api/v1/pods`, `/apis/apps/v1/replicasets`, `/apis/metrics.k8s.io/v1beta1/pods` | A machine's screen: the memory of each service on it, given to the workload its owner references name; nothing where the cluster has no metrics server |
| cronjobs, jobs | `/apis/batch/v1/...` | Infra (scheduled jobs, failed runs), overview |
| persistentvolumeclaims | `/api/v1/persistentvolumeclaims` | Storage (claims of every storage class) |
| services | `/api/v1/services` (only `type: LoadBalancer` is kept) | Network |
| ingresses | `/apis/networking.k8s.io/v1/ingresses` | Network, Apps |
| volumes (Longhorn) | `/apis/longhorn.io/v1beta2/volumes` | Storage |

The pods, the services, the ingresses and the replica sets, of the same reading, also say [on which machine each service runs now](../explanation/visual-shell.md#where-a-service-runs) and which host leads to it. A pod that ended or is being deleted does not count. With `options.endpoints = true`, and only when a service has no selector, `/apis/discovery.k8s.io/v1/endpointslices` is listed too; a role that refuses it leaves those services not known.

Every one needs `get` and `list` (`deploy/kubernetes/paapeos.yaml` grants exactly these). A resource the role does not allow shows as failed (HTTP 403) on its own block; the rest keeps working. A scheduled job is failing when its latest failed run is newer than its last success; a failed run that a later success of the same scheduled job made up for is not listed.

In neutral words ([ADR 24](../adr/0024-neutral-workloads.md)) a namespace is a workload's scope, a deployment a `service`, a stateful set `replicated`, a daemon set `per_machine`, a pod an instance. Every workload declares the verbs `restart`, `diagnose` and `logs`.

Diagnosing a workload reads it (`get` on deployments, stateful sets or daemon sets), its pods by its `matchLabels` selector (`list` pods, at most 50), the events of the workload and of up to ten pods (`list` events with a field selector) and, for an operator, the logs of each container (`get` on `pods/log`, with `tailLines`, `limitBytes` and `sinceSeconds`). The shipped role grants these reads. Container states map to reasons: `CrashLoopBackOff` is a crash loop, `OOMKilled` out of memory, `ImagePullBackOff`, `ErrImagePull` and `InvalidImageName` the image, an unbound claim or a `FailedMount` or `FailedAttachVolume` event the volume.

What it publishes (ADR 33, capability `routes`): every ingress becomes a route, with its hosts, the addresses its controller reports, whether sign-in is in front of it (`nginx.ingress.kubernetes.io/auth-url`, `auth-type`, `auth-signin`, a Traefik middleware with `auth` in its name, or `paapeos.org/sign-in`), its allow-list (`nginx.ingress.kubernetes.io/whitelist-source-range` or `allowlist-source-range`) and whether its controller sees the client's own address: the `LoadBalancer` service that answers on the ingress's addresses has `externalTrafficPolicy: Local`, or the annotation `paapeos.org/proxy-protocol: "true"`. An ingress class with `tunnel` or `cloudflare` in its name is a tunnel route. Node ports and other load balancers are listeners. These are the same `list` calls as above.

Applying a reach (only with `[exposure] apply = true`) writes a `NetworkPolicy` named `paapeos-reach-<backend service>` in the ingress's namespace and the ingress's allow-list annotation, and reads the backend service's selector. It never touches a policy it did not name. It needs `get`, `create`, `update` and `delete` on `networkpolicies` and `patch` on `ingresses` in that namespace (the `paapeos-reach` role in `deploy/kubernetes/paapeos.yaml`).

Restarting (the only other write) patches the pod template's `kubectl.kubernetes.io/restartedAt` annotation, like `kubectl rollout restart`. It needs `patch` on deployments, statefulsets and daemonsets in each namespace allowed for this service in `[actions.allowed_scopes]`; see [allow the restart action](../how-to/allow-restart.md).

## cert-manager

Who issues the house's certificates, in a Kubernetes cluster ([ADR 33](../adr/0033-certificates-and-reach.md)): `ClusterIssuer` and `Issuer` (an internal authority, `ca` or `selfSigned`, or ACME with its directory and whether it proves names with a DNS or an HTTP challenge, and whether it is a staging directory), and every `Certificate` with its names, end (`status.notAfter`), renewal time and readiness. Never a `Secret`.

| | |
|---|---|
| `url`, `token_file`, `ca_file` | As for `kubernetes` |
| `authority_file` | The authority's public certificate, as a PEM file |
| `authority_config_map` | Or a key of a ConfigMap holding it (a trust bundle), as `namespace/name/key` |

Needs `list` on `certificates`, `issuers` and `clusterissuers` of `cert-manager.io`, and `get` on that one ConfigMap.

## certificate-files

An internal authority kept as files: its certificate (`authority_file`, required) and, optionally, a directory of the public certificates it issued (`issued_dir`, `.pem`, `.crt` or `.cer`). A file that holds a private key is refused and its content dropped; paapeOS never reads, keeps or returns a key.

## acme

Obtains one certificate from a public authority and renews it, for a house without a certificate controller ([ADR 55](../adr/0055-certificates-and-proxies-outside-a-cluster.md)). It speaks ACME (RFC 8555) and proves the names with a DNS record, so nothing in the house is reachable from outside. One `[[services]]` entry is one certificate. How to use it, with the proxies: [trust the house](../how-to/trust-the-house.md#without-a-cluster-let-paapeos-obtain-it).

| Option | |
|---|---|
| `names` | 1 to 100 names, such as `["home.example.org", "*.home.example.org"]` |
| `directory` | The authority's ACME directory, over `https`. By default Let's Encrypt's **staging** one, whose certificates no device trusts, so that a first try that fails does not use up the limits of the real one: `https://acme-v02.api.letsencrypt.org/directory` |
| `contact` | An e-mail address, given to the authority when the account is made |
| `agree_terms` | `true` once you read the authority's terms of service |
| `state_dir` | An existing directory the server can write, as an absolute path |
| `resolver` | The DNS server asked, over TCP, whether the record can be seen before the authority is told to look: `address` or `address:port`, one that answers for the public zone |
| `dns` | Who writes the record: `rfc2136`, `cloudflare` or `acme-dns` |

| `dns` | Needs | `token_file` holds |
|---|---|---|
| `rfc2136` (BIND, Knot, PowerDNS and others) | `server` (address or name, port 53 when it has none), `zone`, `key_name`, `algorithm` (`hmac-sha256` by default, `hmac-sha384` or `hmac-sha512`) | The TSIG key's secret, in base64 |
| `cloudflare` | nothing more | An API token that may read the zone and edit its DNS records |
| `acme-dns` | `url` of the server, `username`, `subdomain`; at most two `names` | The account's password |

It writes, under `state_dir`: `<id>/privkey.pem` (ECDSA P-384) and `<id>/fullchain.pem`, which change together, and in `.acme` its account and which directory issued the certificate. Every file has mode 0600 and its directories 0700, for the user the server runs as. Windows has no such modes: give `state_dir` an access list that lets only that user in, which the files inherit. The keys are in these files only, never in the store, a log, the API or the audit log.

It renews when two thirds of the certificate's life have passed, when `names` gains a name and when `directory` changes, or when an operator asks (the action `certificates_renew`). After a failure it waits an hour, then twice as long each time, up to a day, a restart of the server included when `[state] path` is set: without it the waits are forgotten, and a server that restarts in a loop asks the authority each time. Each try is in the audit log as `certificates.renew`. It does not ask the authority for its suggested renewal window, nor use external account binding, which some authorities require.

## traefik

A Traefik that runs outside a cluster ([ADR 55](../adr/0055-certificates-and-proxies-outside-a-cluster.md)): what it publishes and, when told where to write, applying a reach through its [file provider](https://doc.traefik.io/traefik/providers/file/). In a cluster, use `kubernetes`. Written for Traefik 3; a reach needs 2.11 or later, the first with `ipAllowList`.

| | |
|---|---|
| Reads | `GET /api/http/routers`, `/api/http/services`, `/api/http/middlewares` and `/api/entrypoints`, a hundred at a time, following `X-Next-Page` up to 50 pages |
| `url` | Where the API answers (`http://192.0.2.30:8080`), without `/api` |
| `token_file`, `username` | Optional: what a sign-in in front of the API asks for. With `username` it is HTTP Basic, without it a bearer token |
| `addresses` | The IP addresses the proxy answers on. Default: the address in `url`, when it is an IP and not `127.0.0.1`; otherwise how far its routes reach is not known. With a port (`"192.0.2.30:443"`) only a firewall opening to that port counts as an opening to the proxy; without one, any opening to that machine does. The API gives the ports Traefik listens on, which a container publishes under others, so they are not used |
| `sees_clients` | `true` says that Traefik sees each client's own address: no NAT, tunnel or other proxy in front rewrites it. Unset is not known, and then no reach is applied and no allow-list counts ([the proxy trap](../how-to/keep-services-in-the-house.md#the-proxy-trap)) |
| `dynamic_dir` | The absolute path, on paapeOS's machine, of a directory Traefik's file provider watches. Without it paapeOS only reads |

Every HTTP router that is not disabled is a route, except Traefik's own (`@internal`): its hosts (each `Host(...)` of the rule), where it sends (the servers of its service, or of the services it is made of), whether a `forwardAuth`, `basicAuth` or `digestAuth` is in front (a plugin counts as not known), and who its `ipAllowList` lets in. The middlewares of chains and entry points are read too. An allow-list with an `ipStrategy` judges a header, so it is not counted. TCP and UDP routers are not read.

Applying a reach (only with `[exposure] apply = true`) writes one file, `paapeos-reach-<service>.toml`: a copy of the router with the same rule, entry points, TLS and middlewares, one step of priority above the original and with an `ipAllowList` before them. The router you wrote is not changed: it stays under the copy, and removing the file gives it back. paapeOS writes over and removes only files that carry its name and start with `# Written by paapeOS`. The apply is done once the API lists the copy, within `[http] timeout_seconds`, and is put back when it does not. The copy is not renewed by itself. A new rule, service, entry point or higher priority of your router is no longer covered, and Security shows it as a route again; a change of its middlewares, such as a sign-in you add, has no effect while the copy stands. Apply again after changing the router.

It refuses a router that leads to a service of Traefik's own (`@internal`), one under a parent router, a host whose routers lead to several services, a service made of several, and a service with routers of different rules. The routers Traefik makes of one router with several entry points count as one.

## caddy

A Caddy ([ADR 55](../adr/0055-certificates-and-proxies-outside-a-cluster.md)): what it publishes, and applying a reach through its [admin API](https://caddyserver.com/docs/api). That API can change everything and asks nobody to sign in: read [how to reach it safely](../how-to/keep-services-in-the-house.md#a-caddy) before giving paapeOS an address other than `127.0.0.1`. Written for Caddy 2; applying a reach needs 2.8 or later, the first to send the `Etag` as a header.

| | |
|---|---|
| Reads | `GET /config/`, the configuration it runs. It may hold secrets of yours: paapeOS keeps the routes and drops the rest |
| Writes | `PUT /config/apps/http/servers/<server>/routes/<i>/handle/0`, `PATCH` and `DELETE /id/paapeos-reach-<service>`, each with `If-Match` |
| `url` | Where the admin API answers (`http://127.0.0.1:2019`), without `/config` |
| `token_file`, `username` | Optional: what a sign-in in front of the API asks for. With `username` it is HTTP Basic, without it a bearer token |
| `addresses` | The IP addresses the proxy answers on, with a port or not, as for [`traefik`](#traefik). Default: the address in `url`, when it is an IP and not `127.0.0.1`; otherwise how far its routes reach is not known. With `url` on `127.0.0.1`, the first is also taken for the proxy's own machine: a site that sends to `localhost:3000` is matched with a service at that address |
| `sees_clients` | `true` says that Caddy sees each client's own address: no NAT, tunnel or other proxy in front rewrites it. Unset is not known, and then no reach is applied and no allow-list counts ([the proxy trap](../how-to/keep-services-in-the-house.md#the-proxy-trap)) |

Each site is a route: the innermost route that names hosts, or a route of a server that names none. It has its hosts, where its `reverse_proxy` handlers send, whether a sign-in (`basic_auth`, `forward_auth`) is in front of all it answers, and who an allow-list lets in. A site that only redirects or gives a fixed answer is left out. A sign-in for some paths only, a handler of a plugin, or answers of a proxy handled by other routes, count as not known. An allow-list counts when it is written as `not remote_ip <networks>` with a refusal (`respond` with a status from 400, `abort`, `error`), or as `remote_ip <networks>` around the only way in; `client_ip` too, unless the server has `trusted_proxies`. What layer 4 plugins publish is not read.

Applying a reach (only with `[exposure] apply = true`) inserts one handler with the `@id` `paapeos-reach-<service>` at the start of the site: it answers 403 to addresses outside the list. Before writing, paapeOS reads the configuration again: when the route is no longer for the same hosts, or the configuration changes before the write arrives (`412`), nothing is written. Undoing deletes the handler, or puts the earlier list back, and leaves the rest as it is. **A reload from a Caddyfile drops the change**: the plan says so (`until_reload`), and the next look shows the service open again.

It refuses a host with a wildcard, a site that sends to several places or to one made from the request, a site with another name's own destination inside it, a service behind several sites (the same one on `http://` and `https://` counts as two), and a site another one before it answers for.

## cloudflared

A [Cloudflare tunnel](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/) daemon outside a cluster ([ADR 55](../adr/0055-certificates-and-proxies-outside-a-cluster.md)): what it publishes. Read only, no reach is applied through it.

| | |
|---|---|
| Reads | `GET /config` of its [metrics server](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/monitor-tunnels/metrics/): the ingress rules it runs, whether they came from a file or from Cloudflare. The product's documentation does not give this path; it was written from the source of 2026.12.2 |
| `url` | Where the metrics server answers (`http://192.0.2.30:20241`), without `/config`. It listens where `--metrics` says |
| `token_file` | Refused: the metrics server asks nobody to sign in |
| `machine` | The IP address of the machine the daemon runs on: what its `localhost` means. Default: the address in `url`, when it is an IP and not `127.0.0.1`; otherwise a rule that sends to `localhost` is matched with no service by where it sends |

Each host name of the rules is a route of a tunnel, published to the internet, with where its rules send (`http`, `https`, `ws`, `wss`, `tcp`, `ssh`, `rdp` and `smb` addresses; a socket or a built-in service has none). Sign-in is in front only when every rule of the name has `access.required`; otherwise it is not known, because Access can be set at Cloudflare alone, which paapeOS does not read. Rules that answer a status (`http_status:…`) are left out. The rules without a host name, or for `*`, send every other name somewhere, as a tunnel started with `--url` does: together they are one route named `any host name`, with no host names, published to the internet, with where they send, and with a sign-in in front only when every one of them has `access.required`. Such a rule that sends to no address (a socket, `hello_world`) is left out, and with none left there is no such route. An answer of any other shape is an error, never an empty list.

## frp

The client of [frp](https://github.com/fatedier/frp) (`frpc`), outside a cluster: what it asks its server to publish. Read only, no reach is applied through it.

| | |
|---|---|
| Reads | `GET /api/status` of the client's web server (`webServer` in its file), written from the source of 0.72.1. That server can also change the client's configuration and stop it: paapeOS asks nothing else of it |
| `url` | Where it answers (`http://192.0.2.30:7400`), without `/api` |
| `token_file`, `username` | The password and user of `webServer`, both or neither |
| `machine` | As for [`cloudflared`](#cloudflared): what a `localIP` of `127.0.0.1`, the default, means |

Each running proxy is a route of a tunnel, read as published to the internet: the client does not say where its server is reachable from. An `http`, `https` or `tcpmux` proxy has its host names, a `tcp` or `udp` one the server's address and port, and each the local address it sends to. A proxy with a plugin reports no local address, so it is matched by host name only. `stcp`, `sudp` and `xtcp` proxies are left out: only a visitor that holds their key reaches them. A proxy that did not start is left out, and a client that is not connected to its server has none. Sign-in in front is not known.

## docker

| | |
|---|---|
| Reads | The Docker Engine API over HTTP: `GET /info`, `/containers/json?all=1`, `/containers/{name}/json`, `/images/{id}/json` (only for [updates](updates.md)), `/events` (the last hour, bounded) and, for an operator, `/containers/{name}/logs` |
| Provides | `cluster` (the engine as one node, its containers as workloads) and their diagnosis; never a restart |
| Needs | `url` |
| Token | Optional: sent as a bearer token, for a proxy that asks for one |
| Options | none |

Read-only: it never starts, stops or changes a container, so its workloads declare only `diagnose` and `logs`. A container is a `unit`; its scope is its Compose project (`com.docker.compose.project`), or `_` outside any project. A container that exited with code 0 is wanted by no one (`desired` 0); one whose health check fails is not ready. An OOM kill is out of memory, a container that keeps restarting a crash loop, an engine error about a mount or an image the volume or the image. The events of a diagnosis are those of the container's life (`create`, `start`, `die`, `oom`, `health_status`...), not the commands run in it, which include every health check. Tried against Docker Engine **29.10.2**.

While `[updates]` is on, each service of a Compose project is an [item of updates](updates.md#items). What changes one is not this address but the `docker` command, for the projects of [`[[updates.compose]]`](configuration.md#updatescompose) alone.

The Engine API listens on a Unix socket; expose it read-only over HTTP with a socket proxy that allows only `GET` on `info`, `containers`, `events` and, for updates, `images`, and point `url` at it:

```toml
[[services]]
id = "nas"
adapter = "docker"
url = "http://192.0.2.20:2375"   # a read-only socket proxy on the storage box
```

## proxmox

| | |
|---|---|
| Reads | The Proxmox VE API under `/api2/json`: `GET /cluster/resources` (one call for nodes, guests and machines), `/version` and, for a diagnosis, `/nodes/{node}/{qemu,lxc}/{vmid}/status/current` and `/nodes/{node}/tasks?vmid=&limit=50&source=all` (the running ones too: without `source` the product answers the finished ones alone) |
| Provides | `cluster` (its nodes, its virtual machines and containers as workloads) and their diagnosis, never a restart or any other change; `machines` (each node with its processor, memory and root disk) |
| Needs | `url` (port 8006) and `token_file` |
| Token | **Required**: an API token, sent as `Authorization: PVEAPIToken=` followed by what the file holds, `user@realm!name=secret` |
| `ca_file` | The certificate authority of the cluster (PEM), trusted besides the public ones: on a node, `/etc/pve/pve-root-ca.pem`. The certificate must name the host `url` says |
| `machines` | `true` by default. `false` when the nodes are already read from another source of machines, such as `prometheus`, so none is listed twice |

Read-only: its workloads declare only `diagnose`. Give the token the role `PVEAuditor` on `/`; a token made with privilege separation needs that permission for itself, not only its user. The API leaves out what a token may not read without saying so, so an answer that lists no node is an error that names the role, never an empty lab. A token that may read only part of the cluster shows only that part.

A QEMU guest is a `virtual_machine` and an LXC container a `unit`; its scope is its node, so a guest that moves changes its reference. Its name is the guest's, or its number (`vmid`) when the name has other characters than letters, digits, `-`, `_` and `.`, is only digits, or another guest of the node has it too. A running guest is 1 of 1; a stopped one is wanted by no one (0 of 0) unless high availability wants it `started`; a paused one, or one whose node is offline, is 0 of 1. Templates are left out. A diagnosis says when a guest has not started because its latest start task failed, with the error of the task, and lists the guest's tasks as its events. Proxmox keeps no log of a guest, so there is none to read.

The shapes of the answers come from the product's documentation: this adapter has **not** been tried against a Proxmox server.

```toml
[[services]]
id = "hypervisor"
adapter = "proxmox"
url = "https://pve.example.org:8006"
token_file = "/etc/paapeos/secrets/proxmox-token"
[services.options]
ca_file = "/etc/paapeos/pve-root-ca.pem"
# machines = false   # when Prometheus already reads the nodes
```

## libvirt

| | |
|---|---|
| Reads | libvirt's own remote protocol, opened read-only: the host's name, version and memory, the list of virtual machines and the state of each |
| Provides | `cluster` (the host as one node, its virtual machines as workloads) and `machines` (the host with its memory). It never starts, stops or changes one |
| Needs | Nothing for the libvirt of paapeOS's own machine; `url` with `cert_file` and `key_file` for another one |
| Token | Refused: libvirt knows paapeOS by the socket or by the certificate |

| Option | Meaning |
|---|---|
| `uri` | The connection to open on that machine, as `driver:///path`. Default `qemu:///system` |
| `socket` | The read-only socket of this machine, on Linux and other Unix systems. Default `/run/libvirt/libvirt-sock-ro`. Not with `url` |
| `cert_file`, `key_file` | The client certificate and its key (PEM). Required with `url` |
| `ca_file` | The authority that signed the server's certificate (PEM), trusted besides the public ones and `[http] extra_ca_files` |

A virtual machine is a workload of kind `virtual_machine` in the scope `_`, by its name. One whose name has a space or another character a reference cannot hold is shown by its UUID. Its state reads as:

| libvirt says | Ready of wanted |
|---|---|
| running, blocked | 1 of 1 |
| paused, crashed, no state | 0 of 1 |
| shutting down, shut off, suspended by its own system | 0 of 0 |

The host's processor and memory use are not read; node_exporter gives them. The certificate files are read at each connection, so a renewed one needs no restart. A whole reading has the time limit of `[http] timeout_seconds`, and an answer above 4 MiB is refused. Why the client is paapeOS's own is in [ADR 57](../adr/0057-libvirt-remote-protocol.md).

**On the same machine**, the read-only socket is enough. paapeOS's user needs to reach it, and polkit, if libvirt was built with it, must let that user watch (it does by default). In a container, mount the directory of the socket. Where libvirt runs as one daemon per driver, `virtproxyd` answers on the default socket; without it, name the driver's own, such as `/run/libvirt/virtqemud-sock-ro`.

**From another machine**, libvirt listens on TLS, port 16514, and asks for a client certificate signed by the authority it knows ([libvirt's guide](https://libvirt.org/kbase/tlscerts.html)). The server's certificate must carry its name or address as a subject alternative name: the common name alone is not accepted. libvirt opens this port to whoever holds a certificate, for writing too, so keep the key as you would keep root's password, and limit the port to paapeOS's address. TCP without TLS and SASL sign-in are not supported.

```toml
[[services]]
id = "vmhost"
adapter = "libvirt"
url = "tls://vmhost.homelab.example:16514"

[services.options]
ca_file = "/etc/paapeos/libvirt/ca.pem"
cert_file = "/etc/paapeos/libvirt/client.pem"
key_file = "/etc/paapeos/libvirt/client.key"
```

## vaultwarden

| | |
|---|---|
| Reads | `GET /api/config`: whether the vault answers and its version. Never a secret |

## openai

Any server with `GET /v1/models` (Ollama, llama.cpp, vLLM, mistral.rs...). `token_file` holds the API key.

## hf-hub

A Hugging Face-compatible hub (huggingface.co, Hangar, KohakuHub, Olah...).

| | |
|---|---|
| Reads | `GET /api/models?limit=1000[&author=...]`, following the `Link: rel="next"` header on the hub's own host, at most 10 pages |
| `url` | The hub. Default: `https://huggingface.co` |
| `author` | Only the models of this user or organization. **Required** without `url`, so paapeOS never lists the public hub |

## hangar

A Hangar hub through its own API, which says how much of each model is really stored and what the hub is downloading.

| | |
|---|---|
| Reads | `GET /api/hangar/v1/repos?limit=200`, following `next_cursor` when the answer has one, else `offset` while pages come back full, at most 10 pages |
| Queue | `GET /api/hangar/v1/jobs?kind=pull.file&status=...`: every `running` and `pending` job (`limit=100` and `limit=500`, following `next_cursor`, at most 10 pages each), and the newest 100 `failed` and 100 `succeeded`, asked at the same time |
| `token_file` | Optional. A read-only token is enough for both; it is sent as `Authorization: Bearer`, so anyone who may read paapeOS, a viewer included, sees the queue without signing in to Hangar |

The queue on the Machine learning screen, in `GET /api/v1/ml` (`transfers` of each source) and in the MCP tool `machine_learning`:

- **What counts.** File downloads only (`pull.file` jobs), each once. Whole pulls, scans and the hub's housekeeping are left out.
- **States.** `running` is *running*; `pending` is *queued*, or *deferred* when it was tried before (`attempts` above 0) or may only start later (`run_after`); `failed` is *failed*; `succeeded` is *done*. Any other status is *unknown*, never an error.
- **Failures** are shown only while they are the newest job of their file: a file queued, fetched or failed again since is no longer failed.
- **Done** means finished in the last 24 hours. Cancelled jobs are left out.
- **Limits.** At most 50 transfers are listed (running, failed, deferred, unknown, done, then queued, the next to run first); the counts cover every job read. When a list has more pages than paapeOS reads, `complete` is `false` and the screen says the numbers are a minimum.
- **Errors.** When the job list fails, the queue alone shows the error and the models are listed as before. A Hangar without the job list (HTTP 404) says so (`not_found`).
- **Open.** The card links to the service's `url`.

## forgejo

Forgejo or Gitea. The token needs read access only.

| | |
|---|---|
| Reads | `GET /api/v1/repos/search?limit=50&page=N&sort=updated&order=desc`, until `X-Total-Count` is reached, at most 20 pages (1000 repositories) |
| `repositories` | Optional. A list of `owner/name`: each is also read as a project ([ADR 37](../adr/0037-projects.md), [reference](projects.md)). Without it the service only lists repositories. |
| `decision_label` | The label that marks an issue as waiting for the owner; `needs-decision` when absent. Needs `repositories`. |
| Projects read | Under `/api/v1/repos/{owner}/{name}`: `/milestones?state=open`, `/issues?state=open&type=issues`, `/pulls?state=open&sort=recentupdate`, `/branches`, `/releases`; `/issues?state=closed&type=issues&milestones={title}&limit=1` for the first three milestones (what is done is the list's length, `X-Total-Count`); `/commits/{sha}/status` for the ten most recently updated pull requests; and, when the open issues are cut, `/labels` and `/issues?...&labels={name}`. Lists are paged with `limit=50` up to the limits of the [projects reference](projects.md#limits). A status of `warning` is read as not known. |
| `packages` | Optional. A user or an organization of the server: the images and packages it owns are read too ([ADR 91](../adr/0091-packages-and-images.md)), Debian, RPM and NuGet. The token then needs `read:package`. A second owner is a second service. The options below need it. |
| `distribution`, `component` | What the source of APT names, `stable` and `main` when absent: the server's API does not say it. |
| `rpm_group` | The group of the RPM packages, such as `rocky/el9`; none when absent. |
| `public_url`, `limit_gb`, `warn_percent` | As for [every repository of packages](#repositories-of-packages). |
| Packages read | `GET /api/v1/packages/{owner}?type={type}&limit=50&page=N` for `container`, `debian`, `rpm` and `nuget`; `.../{type}/{name}/{version}/files` for the size and the SHA-256 of each file; and `GET /v2/{owner}/{name}/manifests/...` for what an image is made of |
| Writes | Nothing |

## oci

A container registry of the [OCI distribution API](https://github.com/opencontainers/distribution-spec/blob/main/spec.md), at any address, read only ([ADR 91](../adr/0091-packages-and-images.md)).

| | |
|---|---|
| `url` | **Required.** The registry's address, a host and a port without a path, such as `https://registry.example.org`. `https://docker.io` is Docker Hub. |
| `images` | The names of the images, such as `["lab/site"]`. Without it every one the registry lists at `/v2/_catalog` is read. That list is not in the specification, and `docker.io` and `ghcr.io` do not answer it: there the option is required. |
| `username`, `token_file` | Optional: the user, and the file with the password or token. Without `username` the file holds `user:password`, or a bearer token. |
| `public_url`, `limit_gb`, `warn_percent` | As for [every repository of packages](#repositories-of-packages). |
| Reads | `GET /v2/_catalog`, `/v2/{name}/tags/list` and `/v2/{name}/manifests/{reference}`, one more for each platform of an image. When it limits the rate it is not asked again until the time it gives |
| Writes | Nothing |

## nuget

A NuGet feed, anywhere, which is what Chocolatey installs from; read only ([ADR 91](../adr/0091-packages-and-images.md)).

| | |
|---|---|
| `url` | **Required.** An address that ends in `.json` is the service index of [version 3](https://learn.microsoft.com/en-us/nuget/api/overview); any other is a feed of version 2 (OData). |
| `names` | The packages to read, such as `["Tool.Lab"]`. Without it everything the feed lists is read, at most 5,000 versions: name them for a public feed. |
| `username`, `token_file` | Optional, together: the user, and the file with the password or key, sent to the host of `url` only. |
| `public_url`, `limit_gb`, `warn_percent` | As for [every repository of packages](#repositories-of-packages). |
| Reads | Version 3: the index, its search, the list of versions of a name, and the size of each file, from the header of a `HEAD` (or of a `GET` that is not read, where there is none), since the feed says neither size nor sum. Version 2: `Packages()`, `FindPackagesById()` and one entry for each version, with its size and sum |
| Writes | Nothing |

## Repositories of packages

`forgejo` with `packages`, `oci` and `nuget` take these options too:

| | |
|---|---|
| `public_url` | The address the devices take the packages by, when it is not `url`. The lines a device is given have this one, and so have the images that are compared with what runs. |
| `limit_gb` | The most the repository may take, in GiB. Without it there is an amount and no warning. |
| `warn_percent` | From how much of the limit it asks for attention, 1 to 100; `85` when absent. |

Each is read every six hours, and again fifteen minutes after one that failed. What is read is kept in the state store, so it needs [`[state]`](configuration.md#state).

## github

Projects on [GitHub](https://docs.github.com/en/rest), through its REST API (version `2022-11-28`): the repositories `repositories` names, each read as a project ([ADR 37](../adr/0037-projects.md), [reference](projects.md), [how to](../how-to/follow-your-projects.md)). A public repository needs no token. Without one GitHub allows 60 requests an hour for an address, so a reading is kept twelve minutes for each repository of the service (twenty at least) instead of two.

| | |
|---|---|
| `url` | Optional: `https://api.github.com`. For GitHub Enterprise Server, `https://<host>/api/v3`. |
| `token_file` | Optional. A fine-grained personal access token with read-only access to Metadata, Issues, Pull requests, Contents, Commit statuses and Checks, sent as `Authorization: Bearer`. |
| `repositories` | **Required.** A list of `owner/name`, from 1 to 20. |
| `decision_label` | The label that marks an issue as waiting for the owner; `needs-decision` when absent. |
| Reads | Under `/repos/{owner}/{name}`: `/milestones?state=open&sort=due_on&direction=asc`, `/issues?state=open` (pull requests in it are left out), `/pulls?state=open&sort=updated&direction=desc`, `/branches`, `/releases`; `/issues?milestone={number}&state=closed` for the current milestone and, with a token, the next two (what is done is its issues not closed as `not_planned` or `duplicate`); and, for the most recently updated pull requests (ten with a token, two without), `/commits/{sha}/check-runs` and `/commits/{sha}/status`. The repository itself is not asked for. Lists are paged with `per_page=100` up to the limits of the [projects reference](projects.md#limits). |
| Caching | Every answer with an `ETag` is asked again with `If-None-Match`. On a rate limit (`429`, or `403` with `X-RateLimit-Remaining: 0` or `Retry-After`) GitHub is not asked again until the time it gives, and the last reading is shown as older. A reading that fails is tried again after one minute (ten without a token), doubled for each failure in a row up to an hour. At most four requests at a time. |
| Writes | Nothing |

## plex

| | |
|---|---|
| Reads | `GET /library/sections`, `GET /library/sections/{key}/all` (count only) and `GET /status/sessions` |
| Titles and pictures | For the [catalogue a television draws](api.md#the-catalogue-a-television-draws): `GET /library/onDeck`, `GET /library/recentlyAdded`, `GET /library/sections/{key}/all`, `GET /library/metadata/{item}` and its `/children`, and `GET /photo/:/transcode` for a picture at a width. Written from public descriptions of the API and not yet run against a server |
| Search | For the [one search](api.md#media-requests): `GET /library/sections/{key}/all` of each film and series library with a `title` filter (contains) and `includeGuids`, at most 20 titles in all, the libraries taking turns. A comma would mean "or" there, so the longest part of the text without one is asked. Not yet run against a server |
| Players | `GET /clients`: the Plex applications that are open now and say they are players, with their name, product and kind of device. One takes commands when its `protocolCapabilities` hold `playback`; Plexamp, which plays music only, is listed as not taking them |
| Plays on a player | `GET /library/metadata/{item}` (the point reached), `GET /identity`, `POST /playQueues`, `POST /security/token?type=delegation&scope=all`, then `GET /player/playback/playMedia` on the server, with the player in `X-Plex-Target-Client-Identifier`. The server hands the command on; paapeOS never calls a player's own address, nor plex.tv |
| Confirms that it plays | Yes: `GET /status/sessions` must show the player (`Player.machineIdentifier`) on the item, or on an episode of the season or series asked. [Jellyfin](#jellyfin) confirms too; an adapter that cannot would leave the player's own answer |
| `token_file` | **Required.** The Plex token, sent as `X-Plex-Token` to the server only, never in an address and never to a player |
| `player_url` | Where **players** reach the server, which the command tells them: `http://` or `https://`, a host and a port, without a path. The service's `url` when absent; set it when that is a name only paapeOS resolves, `localhost`, or has a path |
| `player_apps` | The application to open on a kind of device, as `"tizen=<id>,android-tv=<id>"`; the platforms are `tizen`, `android-tv`, `android`, `webos` and `desktop`. It replaces the defaults of the platforms it names |
| `public_url` | The address **people** open the server at, `http://` or `https://`. With it, the [page of a title](../how-to/watch-on-another-device.md) has a link **Open in** the server: `<public_url>/web/index.html#!/server/<machineIdentifier>/details?key=%2Flibrary%2Fmetadata%2F<item>`, with the identifier read once from `GET /identity`. The form is the one [python-plexapi](https://github.com/pkkid/python-plexapi/blob/master/plexapi/server.py) builds (`_buildWebURL`); it has not been tried against a server. Without it there is no link: the service's `url` may be an address only paapeOS reaches |

A film starts on a player with a **temporary token** the server makes for it: it has the access of the token in `token_file`, is valid for up to 48 hours and ends when the server restarts. When the server makes none, the command carries none and the player uses its own sign-in.

The defaults of `player_apps`, each found in two independent public sources. Neither Samsung, LG nor Plex publishes the first two, so a television may want another: say it in the option.

| Platform | Default | Read in |
|---|---|---|
| `tizen` | `kIciSQlYEM.plex` | [ha-samsungtv-smart](https://github.com/TheFab21/ha-samsungtv-smart/blob/master/docs/App_list.md), [homebridge-samsung-tizen-applications](https://github.com/blog-razrabotchika/homebridge-samsung-tizen-applications) |
| `webos` | `cdp-30` | [Simple Control's forum](https://forum.simplecontrol.com/t/lg-webos-3-0-application-launch-parameters/2235), [the FHEM module for webOS](https://github.com/klein0r/fhem-docker/blob/master/fhem/core/FHEM/82_LGTV_WebOS.pm) |
| `android-tv`, `android` | `com.plexapp.android` | [Google Play](https://play.google.com/store/apps/details?id=com.plexapp.android), [python-androidtv](https://github.com/JeffLIrion/python-androidtv/blob/master/androidtv/constants.py) |
| `desktop` | none | Only with the option |

**No player listed?** An application is there only while it is open, on a network the server sees, and while its own setting **Advertise as Player** is on (in the application's settings, under *Remote Control* or *Sharing* where it has those pages; Plex [describes it for one of them](https://support.plex.tv/articles/settings-plex-for-apple-tv/)). Not every version shows the setting. An empty list is a normal answer.

## jellyfin

| | |
|---|---|
| Reads | `GET /Library/VirtualFolders`; for each library `GET /Items?parentId=<id>&recursive=true&includeItemTypes=<type>&limit=0&enableTotalRecordCount=true` (count only); and `GET /Sessions`, of which the sessions with something playing are shown |
| `token_file` | **Required.** An API key (Dashboard → API Keys), sent only as `Authorization: MediaBrowser Token="<key>"`. The older `X-Emby-Token` and `api_key` are off by default since Jellyfin 12.0 and are not used |
| Counted | Films, series, albums, music videos, videos and photos, collections or books, by the kind of the library; films and series in a mixed one. A count that fails, or a library of another kind, shows no number |
| `user` | Whose catalogue this is, by name or id: what was watched, the point reached, what comes next and which libraries are seen belong to one person, and an API key is nobody. The server's only enabled user when absent; with several, the catalogue says to set it. The libraries, what is playing and the players do not need it |
| Catalogue | As that user: `GET /UserViews` (libraries of films, of series, and of both), `GET /Items` (a library's films or series, in pages), `GET /Items/{id}` and its `/Ancestors`, `GET /Shows/{id}/Seasons`, `GET /Shows/{id}/Episodes`, `GET /Shows/NextUp`, `GET /UserItems/Resume`, `GET /Items/Latest`; `GET /Users` to find the user. An episode that is known of and not in the library is left out |
| Pictures | `GET /Items/{id}/Images/{type}` as JPEG, made by the server at the width asked for, once the user may see the title |
| Search | For the [one search](api.md#media-requests): `GET /Items` with `searchTerm`, `includeItemTypes=Movie,Series` and the id of `user`, at most 20 titles. It is asked at the root of what that person sees, so the server leaves out the libraries, ratings and tags they may not see. The server looks in the name and in the original name |
| Finding a title | For what a request or a search opens: the same call with the title's name, and only an item whose own `ProviderIds` hold the TMDB id (a film) or TVDB id (a series) asked for is taken. The server has no filter by another service's id, so a title it knows by other names only is not found |
| Players | `GET /Sessions`: the applications signed in now that play something, with the name of the device, the application and the kind of device. One takes commands when it plays video and the server says `SupportsRemoteControl`, which it does while the application is open |
| Plays on a player | `GET /Items/{id}` (the point `user` reached), `GET /Sessions` (that the player is still there), then `POST /Sessions/{id}/Playing` with `playCommand=PlayNow`, the title's id and `startPositionTicks`. The server hands it to the application, which plays with **its own** sign-in: the API key is never given to it, and what is watched there counts for the person signed in on it |
| Confirms that it plays | Yes: `GET /Sessions` must show the player with the title as its `NowPlayingItem`, or an episode of the season or series asked |
| `player_apps` | The application to open on a kind of device, as `"tizen=<id>,android-tv=<id>"`; the platforms are `tizen`, `android-tv`, `android`, `webos` and `desktop`. It replaces the defaults of the platforms it names |
| Playing here | paapeOS does not play this server's files itself: it has the title played in Jellyfin's application. The catalogue says so (`plays_here`), and the television offers no **Play here** for these titles |
| `public_url` | The address **people** open the server at, `http://` or `https://`. With it, the [page of a title](../how-to/watch-on-another-device.md) has a link **Open in** the server: `<public_url>/web/index.html#/details?id=<item>&serverId=<ServerId>`, the form [jellyfin-web](https://github.com/jellyfin/jellyfin-web/blob/v10.9.11/src/components/router/appRouter.js) writes; it has not been tried in a browser against a server. Without it there is no link |
| Versions | Jellyfin 10.9 or later: before it the catalogue's addresses were others. On 12.4 an API key counts items without naming a user |

The defaults of `player_apps`, each found in two public sources:

| Platform | Default | Read in |
|---|---|---|
| `tizen` | `AprZAARz4r.Jellyfin` | [jellyfin-tizen](https://github.com/jellyfin/jellyfin-tizen/blob/master/config.xml), [install-jellyfin-tizen](https://github.com/Georift/install-jellyfin-tizen) |
| `webos` | `org.jellyfin.webos` | [jellyfin-webos](https://github.com/jellyfin/jellyfin-webos/blob/master/frontend/appinfo.json), [the webOS Homebrew repository](https://github.com/webosbrew/apps-repo/blob/main/packages/org.jellyfin.webos.yml) |
| `android-tv` | `org.jellyfin.androidtv` | [jellyfin-androidtv](https://github.com/jellyfin/jellyfin-androidtv/blob/master/app/build.gradle.kts), [Google Play](https://play.google.com/store/apps/details?id=org.jellyfin.androidtv) |
| `android` | `org.jellyfin.mobile` | [jellyfin-android](https://github.com/jellyfin/jellyfin-android/blob/master/app/build.gradle.kts), [Google Play](https://play.google.com/store/apps/details?id=org.jellyfin.mobile) |
| `desktop` | none | Only with the option |

## sonarr, radarr

The two share the same v3 API. `token_file` holds the API key (Settings → General), sent as `X-Api-Key`.

| | |
|---|---|
| Downloads | `GET /api/v3/queue?page=1&pageSize=50` with the series and episode (Sonarr) or the film (Radarr), one line for each series or film. `totalRecords` gives the total; an item the server flags (`trackedDownloadStatus` other than `ok`) is shown with its message, and the poster comes from `/api/v3/mediacover/{id}/poster-{width}.jpg` |
| Missing | `GET /api/v3/wanted/missing?page=1&pageSize=200&monitored=true`: monitored episodes or films not on disk, read page after page up to 10 pages, with the total |
| Versions | Sonarr v3 and v4; Radarr v4 and v5 (the missing list needs a Radarr with `/api/v3/wanted/missing`; an older one shows that block as failed) |

## qbittorrent

| | |
|---|---|
| Reads | `GET /api/v2/transfer/info` (total speeds) and `GET /api/v2/torrents/info?filter=active&sort=dlspeed&reverse=true&limit=50` |
| `username` | Web UI user. With `token_file` (its password), paapeOS signs in at `POST /api/v2/auth/login`, keeps the `SID` cookie and signs in again when it expires |
| Without both | No login: the client must let paapeOS's address in ("Bypass authentication for clients in whitelisted IP subnets") |

`username` without `token_file`, or the other way round, is an error.

## seerr

Overseerr, Jellyseerr or Seerr. `token_file` holds the API key (Settings → General), sent as `X-Api-Key`.

| | |
|---|---|
| Reads | `GET /api/v1/request/count` (how many are pending) and `GET /api/v1/request?take=20&filter=pending&sort=added` |
| Titles | A request names its media by TMDB id; each title is asked once (`GET /api/v1/movie/{id}` or `/api/v1/tv/{id}`) and kept in memory |
| Pictures | A poster or a backdrop of a title that was found or asked for, read from the server's own image proxy (`GET /imageproxy/t/p/{size}/{file}`, or `/imageproxy/tmdb/t/p/{size}/{file}`) and never from the site it comes from. Overseerr has it since 1.31.0 and Jellyseerr since 1.3.0. Since Seerr 3.5.2 it works only with **Enable Image Caching** on (Settings → General); with it off the proxy answers `404` to every picture. A title is then shown as a cover with its name, and **Settings → Services** of paapeOS says that the server serves no pictures and names the option. The refusal is remembered for one minute, so the pictures come within a minute of turning it on |
| Before asking | The same details of a title say its seasons (`seasons`, and `mediaInfo` for those that are there or asked for) and its date (`releaseDate` of a film, `nextEpisodeToAir` of a series) |
| Acts | `POST /api/v1/request`, with the numbers of the seasons or `"all"`, and `DELETE /api/v1/request/{id}` to take one back, after reading that nothing of it arrived. The server deletes no file, and a media manager it already told keeps looking for the title |
| People | Only the display name or user name of who asked is kept; e-mail addresses are not |
| Not tried | Seasons and cancelling are written from the source of Overseerr 1.33 and Seerr 3 and tested with a stand-in |

## prowlarr

Indexers of a [Prowlarr](https://prowlarr.com/) indexer manager, written from its official API description (`openapi.json` in [Prowlarr/Prowlarr](https://github.com/Prowlarr/Prowlarr), API v1). `token_file` holds the API key (Settings → General), sent as `X-Api-Key`.

| | |
|---|---|
| Reads | `GET /api/v1/indexer`, `GET /api/v1/indexerstatus` and `GET /api/v1/health` |
| Shows | How many indexers are configured and enabled; the ones that failed or that Prowlarr disabled, with when they were disabled until and when they failed last (the status list is read first, the status embedded in each indexer when the list has none); the warnings and errors of the health route |
| Healthy | No failing indexer and no health issue: a good notice with the enabled count |

## bazarr

Missing subtitles of a [Bazarr](https://www.bazarr.media/) subtitle manager, what one title has and a search for one, written from its API (`bazarr/api` in [morpheus65535/bazarr](https://github.com/morpheus65535/bazarr)). `token_file` holds the API key (Settings → General → Security), sent as `X-API-KEY`.

| | |
|---|---|
| Reads | `GET /api/badges` (the providers with problems), `GET /api/episodes/wanted?start=0&length=10`, `GET /api/movies/wanted?start=0&length=10` and `GET /api/system/health`. For one title: `GET /api/movies` or `GET /api/series` (which title is which, kept for five minutes; read again for a title that is not there, at most every fifteen seconds), then `GET /api/movies?radarrid[]=N` or `GET /api/episodes?seriesid[]=N` |
| Shows | The first 10 wanted episodes and 10 wanted films with the missing languages by name, the episode as Bazarr writes it (`1x2 — Title`); how many episodes and films are missing subtitles in all; how many providers have problems; the health issues, each with its object and issue |
| Acts | `PATCH /api/movies/subtitles` or `PATCH /api/episodes/subtitles`, only when somebody [asks for a subtitle](api.md#subtitles): Bazarr searches its providers and saves the best one. From 1.5.6 the search is a job, followed in `GET /api/system/jobs`. Its answer does not say whether one was found, so the title is read again |
| Finds a title by | A film by its IMDb id: no version of Bazarr up to 1.6.3 lists the TMDB id, so a film known only by that one answers an error. An episode by its series' TVDB id, or IMDb id, then season and number |
| Languages | A subtitle asked for together with a title is in one of the languages turned on there (`GET /api/system/languages`). Missing are only those of the title's languages profile (Settings → Languages): add a language there for it to be listed |
| Not tried | Written from Bazarr's source, 1.4.5 to 1.6.3, and tested with a stand-in; not yet against a real search |
| Healthy | No wanted item and no health issue: a good notice |

## speedtest-tracker

Latest speed test results of a [Speedtest Tracker](https://docs.speedtest-tracker.dev/) server, written from its official API v1 (`openapi.json` in [alexjustesen/speedtest-tracker](https://github.com/alexjustesen/speedtest-tracker)). `token_file` holds an API token with the `results:read` ability (admin → API tokens), sent as `Authorization: Bearer`; requests send `Accept: application/json`.

| | |
|---|---|
| Reads | `GET /api/v1/results?per.page=10&sort=-created_at` |
| Shows | The 10 newest results with when, download and upload in Mbps, ping and jitter in ms, server and provider; how many results the server holds in all (`meta.total`) |
| Healthy | No result yet: an empty notice |

## firefly-iii

Accounts and balances of a [Firefly III](https://www.firefly-iii.org/) personal finance manager, written from its official API specification, Firefly III API v6.7.8 (`firefly-iii-v6.7.8-v1.yaml`, at [api-docs.firefly-iii.org](https://api-docs.firefly-iii.org/)), and tried against Firefly III 6.7.23. Sensitive: a section that shows `finance` admits nobody until its owner names who ([ADR 25](../adr/0025-personal-modules.md)).

| | |
|---|---|
| Reads | `GET /api/v1/accounts?type=asset&limit=100&page=N`, every page up to 20 (`meta.pagination.total_pages`) |
| Token | A Personal Access Token (Options, Profile, OAuth), sent as `Authorization: Bearer`; `Accept: application/vnd.api+json` |
| Shows | Active asset accounts: name, kind (from `account_role`), `current_balance` in `currency_code` with `currency_decimal_places`; a total per currency of the accounts with `include_net_worth`, never converted |
| Exact | Every amount is read as decimal text (`"1234.56"`, with as many zeros after it as the server writes); a JSON number is refused as invalid. |
| Never | An error names the adapter and what was wrong, never an amount, an account's name or the answer's body. |
| Health | The API specification documents no health route; the service map probes the service's `url`. |

## wger

Body weight and workouts of a [wger Workout Manager](https://wger.de/), written from its official API documentation ([Using the API](https://wger.readthedocs.io/en/latest/api/api.html), REST API v2) and the serializers of wger 2.7, and tried against that version. Sensitive: a section that shows `fitness` admits nobody until its owner names who ([ADR 25](../adr/0025-personal-modules.md)).

| | |
|---|---|
| Reads | `GET /api/v2/userprofile/` (only `weight_unit`), `GET /api/v2/weightentry/?ordering=-date&limit=30`, `GET /api/v2/workoutsession/?ordering=-datetime_start,-date&limit=20` |
| Token | A permanent API key (User settings, API key), sent as `Authorization: Token` |
| Shows | The newest weight and its change since the oldest of the 30 newest weighings; the weighings; the 20 newest workouts with their impression (good, neutral, bad). A session's `date` is read when `datetime_start` is absent (wger before 2.7). |
| Exact | Weights are read as decimal text (`"80.10"`), in the profile's unit (`kg` or `lb`), never converted; a JSON number is refused. |
| Never | Workout notes and every other field of the profile are not read. An error names the adapter and what was wrong, never a value or a date. |

## kavita

Titles in progress and libraries of a [Kavita](https://www.kavitareader.com/) reading server, written from its official API description, version 0.9.1.35 (`openapi.json` in [Kareadita/Kavita](https://github.com/Kareadita/Kavita)), and tried against Kavita 0.9.2. Not sensitive: a section that shows `reading` is seen by every reader, people and agents, unless its owner narrows it ([ADR 25](../adr/0025-personal-modules.md)).

| | |
|---|---|
| Reads | `GET /api/Library/libraries`, `POST /api/Series/on-deck?PageNumber=1&PageSize=20&libraryId=0` |
| Token | The user's auth key (User settings), sent as `x-api-key`. A server that refuses it (one older than that scheme) is asked `POST /api/Plugin/authenticate` with the key, and the token it answers is sent as `Authorization: Bearer`. |
| Shows | The 20 series on deck (with progress), most recently read first: name, library, pages read of pages; the libraries with what they hold (`type`: manga, comics, books, images, light novels). |

## miniflux

Unread entries and feeds of a [Miniflux](https://miniflux.app/) feed reader, written from its official REST API reference ([`internal/api/README.md`](https://github.com/miniflux/v2/blob/main/internal/api/README.md), linked from [miniflux.app/docs/api.html](https://miniflux.app/docs/api.html); the reference of the releases after 2.3.6). Not sensitive: a section that shows `news` is seen by every reader unless its owner narrows it ([ADR 25](../adr/0025-personal-modules.md)).

| | |
|---|---|
| Reads | `GET /v1/feeds/counters`, `GET /v1/feeds`, `GET /v1/entries?status=unread&order=published_at&direction=desc&limit=10` |
| Token | An API key (Settings, API Keys), sent as `X-Auth-Token` |
| Shows | The unread total of every feed; the 10 newest unread entries (title, linked only when its address is `http` or `https`, feed, date); the 20 feeds with the most unread entries; how many feeds fail to refresh (`parsing_error_count`). |
| Never | The feeds' fetch credentials that `GET /v1/feeds` returns (`username`, `password`, `cookie`) are not kept. Titles are what the web wrote: the MCP answers mark them untrusted. |
| Health | `health_path = "/healthcheck"` (documented: `503` when the database is unreachable) |

## home-assistant

A smart home through the [Home Assistant REST API](https://developers.home-assistant.io/docs/api/rest/) (tried against Home Assistant 2026.12.3). `token_file` holds a long-lived access token (your profile in Home Assistant, Security, Long-lived access tokens) of an administrator: Home Assistant tells the areas to no one else, and with another person's token the devices show without them. Shown in the section `home` ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)), at `GET /api/v1/home` and with `paapeos home`.

| | |
|---|---|
| Reads | `GET /api/states` (every entity: state and attributes) and `POST /api/template`, a template that names each entity's area and device (`areas()`, `area_name`, `device_id`). When the template cannot be rendered the devices show without an area; a token refused there is not used to ask for the areas again until it changes or paapeOS restarts, because Home Assistant counts each refusal as a failed sign-in. |
| Shows | Lights (with brightness), switches and `input_boolean`, fans, thermostats (measured and target temperature), covers, locks, alarm panels and scenes, by area; a battery from the entity's `battery_level` or from a battery sensor of the same device, listed by itself when the device shows nothing else (a thermometer, a motion sensor); at most 500 devices. |
| Opens the house | A lock, an alarm panel, and a cover whose `device_class` is not `awning`, `blind`, `curtain`, `damper`, `shade` or `shutter` (a door, gate, garage, window, or none) |
| Acts | `POST /api/services/<domain>/<service>` with `entity_id`: `turn_on`, `turn_off`, `turn_on` with `brightness_pct`, `climate.set_temperature`, `cover.open_cover` and `close_cover`, `lock.lock` and `unlock`, `alarm_control_panel.alarm_arm_away` and `alarm_disarm`, `scene.turn_on`. Only what `[home] allow` names, for an operator, audited. |
| Codes | paapeOS sends none. An alarm panel whose `code_format` is not null or whose `code_arm_required` is true asks for one: "Arm" and "Disarm" then work only once Home Assistant has a default code for that panel, which its state does not tell. The section says so under the devices, and a `400` to such a panel says the same. |

## matrix

One person's inbox on a Matrix homeserver, through the [Client-Server API](https://spec.matrix.org/v1.19/client-server-api/) (specification v1.19, tried against Synapse 1.167.1). `token_file` holds that person's access token (in Element: Settings, Help & About, Access token). `options.person` is the name of the person it belongs to, exactly as paapeOS knows them (an API token's `name`, or the name single sign-on gives): only a caller with that name ever reads it, operators included ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)). One service per person; several are fine.

| | |
|---|---|
| Reads | `GET /_matrix/client/v3/sync` with `use_state_after=true`, a `timeout` under a second that differs in each request (Synapse answers the same request with the same answer for two minutes) and an inline filter (one timeline event per room; the state `m.room.name`, `m.room.canonical_alias` and `m.room.encryption`; no presence or account data), `GET /_matrix/client/v3/account/whoami`; one conversation with `GET /_matrix/client/v3/rooms/{roomId}/messages?dir=b&limit=50` and `GET .../state/m.room.encryption` and `.../state/m.room.name` (404 means none), and for a room without a name `.../state/m.room.canonical_alias` and `GET .../joined_members` |
| Unread | `unread_notifications`: `notification_count`, and `highlight_count` for mentions |
| Invitations | A room you were invited to and did not accept yet is not shown: accept it in a Matrix client first. |
| Writes | `POST /_matrix/client/v3/rooms/{roomId}/read_markers` (`m.fully_read` and `m.read`), `PUT /_matrix/client/v3/rooms/{roomId}/send/m.room.message/{txnId}` (`msgtype` `m.text`) |
| Encryption | Not implemented. A room with `m.room.encryption` is listed as encrypted; none of its messages is shown and a reply to it is refused. `m.room.encrypted` events show as "Encrypted message". |
| Privacy | No error of the adapter quotes a message; nothing is cached, logged, published or audited with what a message says. |

## romm

[Play games](../how-to/play-games.md) says how to host it, keep each person's saves and back it up.

A game library in [RomM](https://docs.romm.app/latest/developers/api-reference/) (read for and tried against RomM 5.5.2; each server also serves its own reference at `/api/docs`). `token_file` holds a client API token (`rmm_` and 64 hex characters, made in RomM under your profile's API tokens), with only the scopes `platforms.read` and `roms.read`. Shown in the section `games` ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)), at `GET /api/v1/games`, searched at `GET /api/v1/games/library` and with `paapeos games`.

| | |
|---|---|
| Reads | `GET /api/platforms` (each platform's `display_name`, `slug`, `rom_count`, `fs_size_bytes`) and `GET /api/roms?limit=10&order_by=created_at&order_dir=desc`, one page (`items`, `total`) of the newest games. A search is `GET /api/roms` by name with `search_term`, `platform_ids` (looked up by the platform's `slug`), `favorite`, `playable`, `limit` and `offset` ([ADR 50](../adr/0050-playing-games.md)) |
| Covers | Through the server (`GET /api/v1/games/{service}/{id}/cover`): the file `path_cover_small` of `GET /api/roms/{id}` names, only under `/assets/romm/resources/` of this server, at most 2 MiB, only `image/*` types. RomM itself hands those files to anyone who reaches it. `url_cover`, a metadata provider's address, is never used |
| Shows | Platforms with at least one game, most first, with their size; how many games in all; the ten newest; a page of what a search finds |
| Plays | Nothing: each title links to `<page>/rom/{id}`, whose Play button picks the player. `<page>` is `options.public_url`; without it, `url`, only when the service is listed among the apps (`category` set). With neither there is no link, as `url` may be an address only this server reaches. RomM keeps the saves, for the RomM account that signs in there |
| `public_url` | Optional: the address people's browsers open (`https://games.example.org`), `http` or `https` |
| Favourites | Those of the account that owns the token |
| Played last | `GET /api/roms?last_played=true&order_by=last_played&order_dir=desc`: the ten games whose `rom_user.last_played` is newest, for the account that owns the token, not for each person. RomM filters by it since 4.6; an older one that answers no time at all is taken as one that does not say, and no row is shown |
| Writes | Nothing |


## sunshine

[Play games](../how-to/play-games.md) says how to register a computer, pair a device and wake it.

A gaming computer that streams with [Sunshine](https://docs.lizardbyte.dev/projects/sunshine/), played on a person's device with [Moonlight](https://moonlight-stream.org) ([ADR 50](../adr/0050-playing-games.md)). One `[[services]]` entry is one computer; `url` is where its Sunshine answers over plain HTTP (`http://tower.example.org:47989`). paapeOS says whether it is off, free or busy, wakes it, waits and hands over: it neither streams nor pairs, and pairing is done in Moonlight, once per device.

| | |
|---|---|
| Reads | `GET /serverinfo`, XML without sign-in: `state` (`SUNSHINE_SERVER_FREE` or `SUNSHINE_SERVER_BUSY`), `hostname` and `uniqueid`. A computer that does not answer in 2 seconds, or refuses the connection, is **off**, which also means asleep or out of reach. **off** is also a name that does not resolve, since in many houses the name of a sleeping computer stops resolving: if waking never helps, check `url`. Set `health_path = "/serverinfo"` so the services' health asks the same |
| `options.mac` | The network card's address (`aa:bb:cc:dd:ee:ff`): over plain HTTP Sunshine answers zeros, so it is configured. Without it the computer cannot be woken |
| `options.broadcast` | Where the magic packet goes, an IPv4 address with or without a port: `255.255.255.255:9` without it |
| `options.apps` | The apps to offer, named as in Sunshine, in the order they are shown. Its app list needs the computer's administrator password, so it is not read. An app is also a **game** by that name, joined with the one of the same name on another computer, case and accents aside; `{ name = "rally.exe", game = "Rally" }` says which game it is, and `game = false` that it is none. `Desktop`, `Low Res Desktop` and `Steam Big Picture`, which Sunshine is installed with, are none unless told otherwise |
| `options.username`, `token_file` | The name and the file with the password of Sunshine's web page, only to give the computer back. Both or neither; without them nothing offers it |
| `options.certificate_file` | The certificate that page presents, as PEM: Sunshine makes its own, which names no host, so exactly this one is accepted. It is the file `credentials/cacert.pem` of Sunshine's configuration folder on the computer. Without it the certificate must be one paapeOS trusts, for the name in the address |
| `options.admin_url` | Where that page answers, when it is not `https` one port after `url`, as Sunshine has it |
| `options.wake_seconds` | How long a wake-up is waited for, 1 to 900 (180 without it) |
| Writes | With the password, `POST /api/apps/close`, which ends what the computer streams (action `gaming_release`): for who started it through paapeOS, and for an operator; audited. Nothing else is asked with it. Waking sends a magic packet (action `gaming_wake`), with the role operator or for a person a rule of `[access]` lets act on the computer; audited. `gaming_wake_cancel` ends the wait; a packet already sent cannot be withdrawn |
| How it was tried | Its state, the pinned certificate, the password and the call that ends what it streams against Sunshine 2026.914 without a graphics card, in the workflow `live`; that a running game ends, only against a stand-in written from its source (2025.924 and 2026.914) |
| Never shows | Whether a device is paired: without a client certificate Sunshine cannot say |

**A magic packet does not leave a container or pod network.** It is a broadcast of the local network: from a container with its own network, or from a pod, it never reaches the computer, and nothing answers to say so. Run paapeOS with host networking, give `options.broadcast` a directed broadcast (`192.0.2.255`) that your router lets through, or run the server on the computer's own network. The computer's firmware and network card must also have Wake-on-LAN turned on.

Who sees the computers is who sees the section `games`: viewers and operators, and members its declared section admits.

## gbs-control

Consoles behind a video converter that runs the open firmware [gbs-control](https://github.com/ramapcsx2/gbs-control), the boards sold as GBS-Control and GBS-C Pro among them ([ADR 61](../adr/0061-consoles-through-a-converter.md)). Written from the firmware's source and from the one the Pro boards ship; not yet run against a real converter. One `[[services]]` entry is one converter. Shown in the section `games` and at `GET /api/v1/games/consoles`.

**The converter asks nobody to sign in**: whoever reaches its address controls it. So paapeOS accepts it only at a private address: loopback, `10/8`, `172.16/12`, `192.168/16`, link-local, or unique local in IPv6. A configuration with any other address is refused. A host name is accepted only while every address it resolves to is private: it is resolved when the server starts and again for each use, and the connection goes to the address that was checked. A name that does not resolve does not stop the server; the converter is shown as not answering. Keep the converter off networks you do not trust: this rule limits paapeOS, not the device.

| | |
|---|---|
| Reads | The converter's web socket on port 81, which says about once a second the slot chosen, the output, the scan lines and the filters |
| `options.consoles` | Each console as `{ name, slot, input }`. `slot` is one character, as the converter's page names it: `A` to `Z`, `a` to `z`, `0` to `9` or one of `-._~()!*:,`. Save the profile of the console in that slot first, on the converter's own page |
| `options.socket_port` | The port of the web socket, only when something forwards it elsewhere |
| Writes | With the role operator, audited: `consoles_select` (`/slot/set`, then `/uc?3`), `consoles_set` (one request for a resolution; one toggle for the scan lines or a filter, sent only when the state says it is needed) and `consoles_restore` (`/gbs/restore-filters`, then `/uc?3`). It saves nothing in a slot, and never restarts or resets the converter |
| Resolutions | `1080p`, `1024p`, `960p`, `720p`, `480p`, `downscale`, `passthrough`; the state also says `custom`, the slot's own profile. They can be chosen only while there is a picture |
| Filters | `line_filter`, `peaking`, `step_response` |
| When a change fails | The state read before it is put back, and the failure says whether that worked |
| Never shows | Whether the slot has a profile for the console's signal: without one the firmware loads its own default and does not say so |
| Never does | Switch the television's input: it names the one to choose |

The device is small: one conversation with it at a time, each request with a limit of 4 seconds, and a change is waited for up to 8 seconds in what it says of itself. The server must be on a network that reaches it.

## immich

One person's photo library on an Immich server, read only, written from Immich's [OpenAPI specification](https://api.immich.app/) at version 3.4.3 and tried against 4.0.1. `token_file` holds **that person's own** API key (Account settings, API keys) with the permissions `user.read`, `asset.read`, `asset.view`, `asset.statistics` and `album.read`, sent as `x-api-key`. `options.person` is the name of the person it belongs to, exactly as paapeOS knows them (an API token's `name`, or the name single sign-on gives): only a caller with that name ever sees it, operators included ([ADR 29](../adr/0029-studio.md)). One service per person; several are fine.

| | |
|---|---|
| Reads | `GET /api/users/me` (the key's own user id, once), `GET /api/assets/statistics?isTrashed=false`, `POST /api/search/metadata` (newest first, `visibility: timeline`, `withExif: false`, `withPeople: false`), `GET /api/albums?isOwned=true`, `POST /api/search/smart` (or, when the server answers that smart search is off, `POST /api/search/metadata` by `originalFileName`), `GET /api/assets/{id}` and `GET /api/assets/{id}/thumbnail?size=thumbnail` |
| Keeps | Only what the key's own user owns (`ownerId`): a partner's photos and shared albums are dropped (a search reads on, at most ten pages, until it has enough of the person's own), and a thumbnail is served only of the person's own asset |
| Leaves out | Places (EXIF location), faces and people: never asked for, never read |
| Thumbnails | Through the server (`GET /api/v1/studio/photos/{service}/{id}/thumbnail`), at most 2 MiB, only `image/*` types, `Cache-Control: private` and `Cross-Origin-Resource-Policy: same-origin` |
| Logs | Nothing; an error names `immich` and the HTTP status, never a value |

## folder

A folder of the machine paaped runs on, local or mounted (a disk, an NFS or
SMB mount the system made), as a source of files ([ADR 36](../adr/0036-files.md)), read only until
`options.writers` says who may change it ([who writes](#who-writes)).
`options.path` is its absolute path; `options.person` names the one person
it belongs to, or `options.readers` the people it is shared with.

| | |
|---|---|
| Reads | Each operation opens the root again and resolves the path beneath it through a directory handle that cannot be left (`cap-std`: `openat2(RESOLVE_BENEATH)` on Linux, a checked walk elsewhere); each piece of a file is resolved again |
| Leaves out | A link that leads out of the root (from listings; "no such entry" when asked), devices, sockets and pipes, names that are not text or not a valid component (a backslash, a name Windows keeps) |
| Did not answer | A root that cannot be opened (a disk not mounted) is "the folder cannot be opened", never an empty folder |
| Windows | A `:` in any name is refused (a drive, or a stream of a file) |
| Threads | At most 4 at a time per folder: a mount that hangs keeps its threads, not the server's |
| Writes | Nothing without `options.writers`. With it, only beneath the root, never through a link that leads out, and never over a name that is taken: the system's rename that refuses one (Linux, macOS), or a second name for the file, which a file system without hard links does not have and then nothing is renamed |
| Logs | Nothing; an error names `folder`, never a path |

## smb

A share of an SMB server (Samba, Windows, a storage box), as a source of
files, through [`smb2`](https://crates.io/crates/smb2), a client
in pure Rust: no `mount`, no `smbclient`, no C library ([ADR 36](../adr/0036-files.md)).
`url` is `smb://server[:port]/share[/folder]` (port 445 by default; the
folder, when given, is the source's root); `options.user` is the account,
`token_file` its password; `options.person` or `options.readers` say who
reads it, and `options.writers` [who writes](#who-writes): nobody without it.

| | |
|---|---|
| Insists on | SMB 3.0 or newer (SMB 1 is never offered, SMB 2.x is refused); signing of every message (an unsigned or wrongly signed answer is refused); encryption whenever the server offers a cipher (`encryption = "required"` refuses a server that offers none); an account, never a guest or anonymous session, even when the server would map a bad password to its guest |
| Does not follow | DFS referrals (a server cannot send the credential elsewhere), links the server marks as links (reparse points), at any component of a path. A link Samba follows by itself shows as the folder it leads to: a source rooted in a folder of a share stays there only when the share says `follow symlinks = no` |
| Limits | SMB 2 is refused on a connection that only negotiates, before the password is sent; a listing is read a batch at a time and stops past 10 000 entries; each call runs within `[http] timeout_seconds`, and a call cut short drops its session |
| Names | Characters Windows forbids are carried the way macOS and Windows clients carry them (U+F0xx); on Samba, give the share `vfs objects = catia` (or `fruit`) with the same mapping, or those names are shown mangled |
| Permissions | Those of the one account it signs in with; paapeOS decides which people see the source, the server what the account reads |
| Writes | Nothing without `options.writers`. With it, the account needs write access to the whole source, its root included. Never over a name that is taken, and never through a link: the server is asked what it calls each place first (`FileNormalizedNameInformation`), since Samba follows links without saying so. A server that does not answer that (Windows before version 1803, SMB 3.0.2) is written, but nothing is erased there. A copy within the share is made by the server when it can |
| Logs | Nothing; an error names `smb` and what went wrong, never a path or the password |
| Tested | Against Samba in a container in the Linux CI (`samba` job) |

### Who writes

For both `folder` and `smb` ([ADR 93](../adr/0093-writing-files.md)). A source
is read only until its options say who may do what:

```toml
[services.options]
readers = ["ana", "bruno"]
writers = { ana = ["all"], bruno = ["upload"] }
agents = { ana = ["new_folder", "upload"] }
```

`writers` is by person, who must also be the `person` or among the `readers`.
`agents` is what the programs of that person may do, with a credential
granted `files`: never more than the person, and nothing when it is left out.

| Right | What it allows |
|---|---|
| `new_folder` | Making a folder |
| `rename` | Another name in the same folder |
| `move` | Another folder; to another source, with `trash` here and `copy` there |
| `copy` | A copy put in this source |
| `upload` | Sending a file to it |
| `trash` | Sending something to the trash, also to make room for what replaces it |
| `restore` | Taking something back from the trash |
| `erase` | Erasing what is in the trash before its 30 days end |
| `all` | Every one of them |

What paapeOS keeps in a source, the trash and what is on its way in, is in the
folder `.paapeos` at its root. Other programs see it; paapeOS shows it nowhere.

## comfyui

An image generator on a ComfyUI server, written from its server routes ([docs.comfy.org](https://docs.comfy.org/development/comfyui-server/comms_routes) and `server.py` of release 0.49.2) and tried against 0.49.3. It runs the workflows of [`[studio.images]`](configuration.md#studioimagesworkflows) ([ADR 29](../adr/0029-studio.md)). **ComfyUI has no authentication of its own**: keep it on a network only paapeOS reaches.

| | |
|---|---|
| Reads | `GET /models/checkpoints` (the models a workflow may name), `GET /queue` (running, then waiting in order), `GET /history?max_items=N` and `GET /history/{id}` (state, times from `execution_start` to `execution_success`, `execution_error` or `execution_interrupted`, results) |
| Writes | `POST /prompt` with the filled workflow, `client_id: "paapeos"` and `extra_data.paapeos` (who asked and the workflow's id) |
| Results | `GET /view?filename=&subfolder=&type=output`, only for a file the job's own `outputs` name (never a temporary preview, never a name with `..`), at most 32 MiB, only `image/*` |
| Content | paapeOS adds no filter; what the generator makes is the operator's policy |

## adguard-home

A DNS filter served by AdGuard Home ([ADR 28](../adr/0028-network-services.md)). Written from the API's OpenAPI description, `openapi/openapi.yaml` of the AdGuard Home repository as released with **v1.0.2**; every call used has been the same since v0.107.79. Tried against **v1.0.3**.

| | |
|---|---|
| Reads | `GET /control/status` (`protection_enabled`, `protection_disabled_duration` in milliseconds), `GET /control/stats` (`num_dns_queries`, `num_blocked_filtering`, `top_blocked_domains`), `GET /control/rewrite/list`, `GET /control/filtering/status` (`user_rules`), `GET /control/dhcp/status` |
| Changes | `POST /control/protection` `{enabled, duration}`, `POST /control/rewrite/add` and `/delete` `{domain, answer}`, `POST /control/filtering/set_rules` `{rules}` |
| Lists | A name is allowed with the user rule `@@\|\|name^` and blocked with `\|\|name^`. Only those two forms are read or written; every other user rule is kept as it is, in its place. The API replaces the whole list, so paapeOS changes it one call at a time |
| `username` | With `token_file` (its password), sent as HTTP Basic on every request. Both or neither |
| Query log | `GET /control/querylog?limit=N`, only through the opt-in query route (`[network] query_log`) |

## pihole

A DNS filter served by Pi-hole **6** (the REST API of FTL; Pi-hole 5's `admin/api.php` is not supported). Written from the OpenAPI description in the FTL repository (`src/api/docs/content/specs`, API 6.0 as shipped with **FTL v6.9**) and docs.pi-hole.net/api. Tried against Pi-hole **2026.12.0** (FTL v6.9.1).

| | |
|---|---|
| Session | `POST /api/auth` `{password}` gives a `sid`, sent as `X-FTL-SID`; every operation signs in and out (`DELETE /api/auth`), because sessions are few (16 by default). One operation signs in at a time: Pi-hole answers 429 to the fourth password it is asked to check at once. Without `token_file` no session is opened, for a Pi-hole without a password |
| Reads | `GET /api/dns/blocking` (`blocking`, `timer` in seconds), `GET /api/stats/summary` (`queries.total`, `queries.blocked`), `GET /api/stats/top_domains?blocked=true&count=N`, `GET /api/config/dns/hosts`, `GET /api/domains` (exact names only), `GET /api/config/dhcp/active` and `GET /api/dhcp/leases` |
| Changes | `POST /api/dns/blocking` `{blocking, timer}`, `PUT` and `DELETE /api/config/dns/hosts/{IP NAME}`, `POST /api/domains/{allow\|deny}/exact` and `DELETE /api/domains/{allow\|deny}/exact/{name}` |
| `token_file` | The web password, or better an application password (Settings → Web interface / API). Changing records and lists with an application password needs `webserver.api.app_sudo = true` on the Pi-hole |
| Query log | `GET /api/queries?length=N`, only through the opt-in query route |

## headscale

A mesh way in served by Headscale, the coordination server for Tailscale clients ([ADR 28](../adr/0028-network-services.md)). Written from `gen/openapiv2/headscale/v1/headscale.swagger.json` at **v0.29.8** and headscale.net/stable/ref/api. It speaks `/api/v1`, which Headscale freezes in 0.30 and plans to remove in 0.33 (replaced by `/api/headscale/v0`). Tried against **v0.29.9**.

| | |
|---|---|
| `token_file` | An API key (`headscale apikeys create`), sent as `Authorization: Bearer` |
| Reads | `GET /api/v1/node`: name (`givenName`), user, addresses, `online`, `lastSeen`; a node whose `expiry` has passed cannot come in (the year 1 means never) |
| Enrol | `GET /api/v1/user?name=` for the id of `options.user`, then `POST /api/v1/preauthkey` `{user, reusable: false, ephemeral: false, expiration: one hour}`. The answer is the command `tailscale up --login-server <public_url> --authkey <key> --hostname <device>`, shown once |
| Revoke | `DELETE /api/v1/node/{id}` |
| `user` | The Headscale user new devices belong to; without it, enrolling is refused |
| `public_url` | The address devices use (`https://vpn.example.org`); `url` when absent. The probe resolves it and says when it is a private address, behind carrier-grade NAT or not routable |

## wg-easy

A WireGuard tunnel managed by wg-easy **15**. wg-easy says its API is not yet stable nor documented; this adapter was written from its server's routes at **v15.5.0** (`src/server/api/client`) and wg-easy.github.io/wg-easy/latest/advanced/api. wg-easy 14's API is not supported. Tried against **v15.5.0**.

| | |
|---|---|
| `username` | A user of the web interface; `token_file` holds its password, sent as HTTP Basic. A user with two-factor sign-in cannot use the API |
| Reads | `GET /api/client`: name, addresses, `enabled`, `latestHandshakeAt` (connected when the last handshake is under three minutes old) |
| Enrol | `POST /api/client` `{name, expiresAt: null}`, then `GET /api/client/{id}/configuration`: the WireGuard file with the device's private key, shown once as text and QR code. When the file cannot be read, the new client is deleted again |
| Revoke | `DELETE /api/client/{id}`, after finding the device in the list: wg-easy answers success for one that is not there too |
| `endpoint` | `host:port` devices dial (the server's WireGuard port); the host of `url` when absent |

## tailscale

A tailnet of Tailscale's own coordination service, **read only** ([ADR 28](../adr/0028-network-services.md)). Written from the API's OpenAPI description (`https://api.tailscale.com/api/v2?outputOpenapiSchema=true`, version `v2`, December 2026) and tailscale.com/kb/1215/oauth-clients. Tailscale calls the endpoints stable and the description itself unstable.

| | |
|---|---|
| `url` | The API, `https://api.tailscale.com/api/v2` when absent; another address for a proxy in front of it |
| `token_file` | An API access token (`tskey-api-...`), sent as `Authorization: Bearer`. With `oauth_client_id`, the secret of an OAuth client (`tskey-client-...`) instead: paapeOS trades it at `POST /oauth/token` for a token that lasts one hour, and makes another five minutes before it ends. Read scopes are enough: `devices:core:read`, and `auth_keys:read` or `api_access_tokens:read` for the keys |
| `tailnet` | The tailnet id (`T1234CNTRL`, on the General settings page) or its legacy name; `-`, the credential's own tailnet, when absent |
| `oauth_client_id` | The id of the OAuth client whose secret `token_file` holds |
| Devices | `GET /tailnet/{tailnet}/devices?fields=all`: the machine name (`hostname`), whose it is (its tags when tagged, otherwise `user`), `addresses`, online (`connectedToControl`), `lastSeen`; a device not `authorized` or whose key has ended cannot come in |
| When a key ends | `keyExpiryDisabled` is "never"; otherwise `expires`. A device without them says nothing, never a date made up |
| What is published | `advertisedRoutes`, each approved when it is also in `enabledRoutes`; `0.0.0.0/0` and `::/0` are an exit node. Funnel and Serve are set on each device and the API does not report them, so paapeOS does not say what they publish |
| Keys | `GET /tailnet/{tailnet}/keys`: id, kind (`keyType`: joins devices, API access, OAuth client, federated identity), description, `created`, `expires`; never the secret. Which keys a credential sees is Tailscale's rule: a person's API token sees that person's keys, an OAuth client's token its kind of key. An entry with only an id, as older answers gave, is read again with `GET /tailnet/{tailnet}/keys/{id}` (50 at most) |
| Size | The devices answer is read up to 8 MiB, the keys up to 1 MiB, one key or a token up to 64 KiB; a longer answer is `invalid`, never cut and read in part |
| Enrol, revoke | Never: devices are let in and taken out in Tailscale. The screens offer neither, and the API refuses both for this source |
| From outside | Devices come in through Tailscale's coordination server, `controlplane.tailscale.com`, which the probe resolves |

## opnsense

An OPNsense firewall, **read only** ([ADR 28](../adr/0028-network-services.md)). Written from docs.opnsense.org/development/api (core, the 26.7 series; checked against the controllers of 26.7.11).

| | |
|---|---|
| `token_file` | The API key and secret, as the file OPNsense offers to download (`key=...` and `secret=...` lines) or as `key:secret`; sent as HTTP Basic |
| Reads | `GET /api/firewall/filter/get_interface_list` (zones), `GET /api/firewall/filter/search_rule` (rules), `GET /api/firewall/d_nat/search_rule` (port forwards, since 26.1; older releases say they have none), `GET /api/kea/leases4/search` (DHCP leases with Kea) and `GET /api/trust/cert/search` (certificates and when they end) |
| `outside` | The zone ids that face the internet (`["wan"]` when absent). What is open to the outside is every enabled port forward on such a zone and every enabled rule that lets traffic in through it |
| Changes | None. OPNsense 26.7 removed the filter's savepoint and automatic rollback from its API (`savepoint`, `apply/{revision}`, `cancel_rollback`), so a change paapeOS made would stay even if it cut you off. ADR 28 allows firewall changes only with such a rollback, so this adapter reads and never writes |

## newpipe

An optional video application on the person's own device, [NewPipe](https://newpipe.net) ([ADR 54](../adr/0054-video-links.md)). The server reads nothing and calls nothing: the entry only says, in `GET /api/v1/services`, that this house hands video links to it (capability `video-links`). It needs no `url` and no `token_file`; without an address its state is unknown, not down. Without the entry a client opens links as the system does by default. Like any service, a member sees it only where a rule of `[access]` grants it.

| Where | Video links |
|---|---|
| Android telephone | handed to NewPipe (`org.schabi.newpipe`), installed by the person |
| Android television | handed over by the television's host application |
| Tizen, iOS, desktop | not available, and said so; the ordinary link where there is a browser |

The Android client hands the links over ([how to](../how-to/open-videos-in-an-application.md)); the television's handover is not there yet. Subscriptions and playlists stay in the person's own application. The links themselves come from what paapeOS already shows, such as the headlines of a feed reader.

## web

Any service with an address. It is on the map and its address is checked; nothing is read from it. The check counts 2xx, 3xx, 401 and 403 as up (the service answers, maybe with a login page), 404, 410 and 421 as degraded (something answers, but not the service), and 5xx or no answer as down.

## Channels of the communications layer

Not services: the channels of `[comms.channels]` ([ADR 18](../adr/0018-communications.md)), in `paapeos_providers::comms`. Their options are in [configuration](configuration.md#commschannelsname), what each sends in [communications](comms.md).

| Adapter | Sends | Reports |
|---|---|---|
| `smtp` | E-mail through an SMTP server, with `STARTTLS` or implicit TLS, `AUTH PLAIN` or `LOGIN` | The server's reply, typed: `auth`, `recipient_rejected`, `throttled`, `rejected`, `tls`, `protocol`... |
| `push` | A JSON `POST` to an ntfy-style push server | The HTTP status, typed |
| `webhook` | A JSON `POST` signed with HMAC-SHA256 | The HTTP status, typed |
| `centre` | A notification in the recipient's notification centre | Delivered, in the same transaction |

## Tried against live products

Every adapter is tested against answers written from its product's documentation. These were also tried against the product itself, by the workflow [`live`](https://github.com/Mpaape/paapeos/blob/main/.github/workflows/live.yml) ([how](https://github.com/Mpaape/paapeos/blob/main/CONTRIBUTING.md#live-tests)). An adapter that is in neither table has not been, except `smb`, which `ci` tries against a real Samba on every change.

| Adapter | Product version | Date | How |
|---|---|---|---|
| `acme` with `rfc2136` | Pebble 2.10.3, Knot DNS of Debian 12 | 2026-12-22 | [`reach/acme`](https://github.com/Mpaape/paapeos/blob/main/.github/live/reach/acme.sh): a name and its wildcard issued, the chain checked against the authority's root, not renewed before its time, a renewal asked for that changes key and chain, a wrong TSIG key that leaves both as they were. `cloudflare` and `acme-dns` were not |
| `adguard-home` | 1.0.3 | 2026-12-22 | [`network/adguard-home`](https://github.com/Mpaape/paapeos/blob/main/.github/live/network/adguard-home.sh): a local record added, answered over DNS and removed; a name blocked, counted, allowed and taken off, with the owner's own rule kept; a pause and its end; twenty calls in a row and five at once; a wrong password |
| `caddy` | 2.11.9 | 2026-12-23 | [`reach/caddy`](https://github.com/Mpaape/paapeos/blob/main/.github/live/reach/caddy.sh): a Caddyfile with a sign-in, `forward_auth`, a wildcard site, an allow-list and a site over HTTPS with a certificate of Caddy's own authority; a reach applied to four sites, the HTTPS one among them: 200 from the house's network (401 where it asks to sign in), 403 from another; widened to the VPN; undone to the same configuration; the same through a password in front of the admin API; a stale `Etag` (412) and a plan from before another change write nothing; dropped by `caddy reload`. A certificate from a public authority was not asked for |
| `comfyui` | 0.49.3 | 2026-12-22 | [`studio/comfyui`](https://github.com/Mpaape/paapeos/blob/main/.github/live/studio/comfyui.sh): built from its tag, on a processor alone; a job that saves an image, one that fails, one of another program, a workflow it refuses. No model was run |
| `docker` | Docker Engine 29.10.2 | 2026-12-22 | [`network/docker`](https://github.com/Mpaape/paapeos/blob/main/.github/live/network/docker.sh): a healthy container and one that failed: the node, both workloads, the exit code, the events, the logs of both outputs. [`updates/compose`](https://github.com/Mpaape/paapeos/blob/main/.github/live/updates/compose.sh), with the runner's Docker Compose: a project of two files and a registry: an update that rewrites one text, a version that crashes put back with its file, one that does not exist, an image from a variable and files edited since, both refused |
| `firefly-iii` | 6.7.23 | 2026-12-22 | [`personal/firefly-iii`](https://github.com/Mpaape/paapeos/blob/main/.github/live/personal/firefly-iii.sh): 105 accounts on two pages, one closed, a balance after a payment, totals in two currencies, a wrong token |
| `frp` | 0.72.1 | 2026-12-22 | [`reach/frp`](https://github.com/Mpaape/paapeos/blob/main/.github/live/reach/frp.sh): a server and a client with its web server behind a password: a proxy by host name that answers through the server, one by port to the client's own machine, and an `stcp` one that is left out; a wrong password. `https`, `udp` and `tcpmux` proxies, plugins and a web server with TLS were not |
| `headscale` | 0.29.9 | 2026-12-22 | [`access/headscale`](https://github.com/Mpaape/paapeos/blob/main/.github/live/access/headscale.sh): a Tailscale client joins with the command enrolling gives, is seen online, then offline, and is taken out; its used key lets nobody in again; a user that is not there, a wrong key |
| `home-assistant` | 2026.12.3 | 2026-12-22 | [`house/home-assistant`](https://github.com/Mpaape/paapeos/blob/main/.github/live/house/home-assistant.sh): the `demo` integration; areas, devices and a battery; a light switched, dimmed and read back, a thermostat set, a scene run; a person who is not an administrator, a wrong token |
| `immich` | 4.0.1 | 2026-12-22 | [`studio/immich`](https://github.com/Mpaape/paapeos/blob/main/.github/live/studio/immich.sh): two photos, an album, a partner's newer photo and shared album that stay out, a thumbnail, and the search by file name with machine learning off. Smart search and videos were not |
| `jellyfin` | 12.4 and 10.9.11 | 2026-12-22 | [`lab/jellyfin`](https://github.com/Mpaape/paapeos/blob/main/.github/live/lab/jellyfin.sh), on 12.4: four libraries, of films, series, music and no kind, scanned from clips made for it and counted with an API key that names no user; a film playing, an episode paused and a device that plays nothing; a wrong key. [`media/jellyfin`](https://github.com/Mpaape/paapeos/blob/main/.github/live/media/jellyfin.sh): a film, a series of two seasons, one watched and one begun, and a series nobody began, as one of two people sees them; a poster; the refusal without `user`; a session with an open connection told to start an episode where it was left and a film from the beginning, and one that is not there; on 2026-12-23, a search by name and titles found by their TMDB and TVDB ids, also as a person who may see the films only. A real television's application was not |
| `kavita` | 0.9.2 | 2026-12-22 | [`personal/kavita`](https://github.com/Mpaape/paapeos/blob/main/.github/live/personal/kavita.sh): a library scanned from one comic archive, two of its five pages read, wrong keys |
| `matrix` | Synapse 1.167.1 | 2026-12-22 | [`house/matrix`](https://github.com/Mpaape/paapeos/blob/main/.github/live/house/matrix.sh): two people and three rooms; unread and mentions, a thread, a reply the other person receives, mark read, a renamed room; a reply to an encrypted room refused, a wrong token |
| `miniflux` | 2.3.6 | 2026-12-22 | [`personal/miniflux`](https://github.com/Mpaape/paapeos/blob/main/.github/live/personal/miniflux.sh): two feeds, three unread entries, a feed that fails to refresh, a wrong key |
| `node-list` | node_exporter 1.13.1 | 2026-12-22 | [`lab/node-list`](https://github.com/Mpaape/paapeos/blob/main/.github/live/lab/node-list.sh): a machine's memory and root filesystem, equal to what the system itself says, and its processor use after two readings; a port that answers; an exporter and a port that do not, shown as down. ZFS pools were not |
| `pihole` | Pi-hole 2026.12.0 (FTL 6.9.1) | 2026-12-22 | [`network/pihole`](https://github.com/Mpaape/paapeos/blob/main/.github/live/network/pihole.sh): a local record added, answered over DNS and removed; a name blocked, counted, allowed and taken off, with the owner's own rule kept; a pause and its end; twenty calls in a row and five at once; a wrong password |
| `romm` | 5.5.2 | 2026-12-22 | [`studio/romm`](https://github.com/Mpaape/paapeos/blob/main/.github/live/studio/romm.sh): two versions of a homebrew game and a file for Windows, without metadata providers; search, platform, pages, favourites and what a browser plays; an uploaded cover, a game without one |
| `traefik` | 3.8.3 | 2026-12-22 | [`reach/traefik`](https://github.com/Mpaape/paapeos/blob/main/.github/live/reach/traefik.sh): the file provider and two entry points; a reach applied to a plain router and to one with a sign-in on both entry points: 200 from the house's network, 403 from another, one route instead of two; widened to the VPN; undone to the first state, with the owner's file untouched. An API behind a sign-in, and other providers (Docker labels), were not |
| `uptime-kuma` | 2.5.13 | 2026-12-22 | [`lab/uptime-kuma`](https://github.com/Mpaape/paapeos/blob/main/.github/live/lab/uptime-kuma.sh): a monitor that is up, one that is down and one with retries left, which stays out; a name with quotes, a comma and braces; an address with a password, which is not kept; the login refused once there is an API key. A monitor under maintenance was not seen |
| `wg-easy` | 15.5.0 | 2026-12-22 | [`access/wg-easy`](https://github.com/Mpaape/paapeos/blob/main/.github/live/access/wg-easy.sh): a device brings its tunnel up with the configuration enrolling gives, the DNS line aside, is seen connected, and is taken out, after which nothing answers it; a device that is not there, a wrong password |
| `wger` | 2.7 | 2026-12-22 | [`personal/wger`](https://github.com/Mpaape/paapeos/blob/main/.github/live/personal/wger.sh): the 30 newest of 31 weighings and the 20 newest of 21 workouts, a wrong key. The same once on 2.6.0, whose workouts have a day instead of a start |

Not tried, and why:

| Adapter | Why |
|---|---|
| `cloudflared` | A named tunnel needs an account at Cloudflare; its answer is read as its source writes it |
| `opnsense` | OPNsense is a firewall on FreeBSD with no container image: it needs a virtual machine or a device of its own |
| `libvirt` | Not run against a daemon yet; the messages follow the protocol's definition in libvirt's source |
| `proxmox` | It needs a machine of its own, or a virtual one; the shapes of its answers come from the product's documentation |
| `truenas` | It needs a machine of its own, or a virtual one; it is tested against a local server that speaks its protocol |
| `sunshine` | It needs a computer with a graphics card to stream and one that sleeps to wake; its answer is read as its source writes it |
| `gbs-control` | It needs the converter and a console; its requests and its state are read as the firmware's source writes them |
| `plex` | A Plex server answers only once an account at plex.tv has claimed it |
| `tailscale` | It reads the API of a commercial service, which needs an account there |
