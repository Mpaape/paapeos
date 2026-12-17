# Adapters reference

Every kind of service paapeOS can read, what it reads, and the keys each one accepts. The same list, as data, is at `GET /api/v1/adapters` and `paaped --adapters`. How services, adapters and capabilities fit together is in [Services and adapters](../explanation/services-and-adapters.md).

Every service takes the common keys `id`, `adapter`, `name`, `url`, `token_file`, `runs_on`, `category` and `health_path` (see [the configuration reference](configuration.md#services)). The tables below say, per adapter, whether `url` and `token_file` are used, and which `[services.options]` keys exist. An option an adapter does not know is an error that names the service.

## Summary

| Adapter | Capabilities | `url` | `token_file` | Options |
|---|---|---|---|---|
| `prometheus` | machines (also pools and disks) | required | optional, sent as `Authorization: Bearer` | – |
| `alertmanager` | alerts | required | optional, bearer | `filter`, `ignore` |
| `gatus` | checks | required | optional, bearer | – |
| `kubernetes` | cluster, volumes | optional (in-cluster address) | optional (in-cluster service account token) | `ca_file`, `discover_ingresses`, `longhorn` |
| `vaultwarden` | vault | required | refused | – |
| `openai` | models | required | optional, bearer (API key) | – |
| `hf-hub` | models | optional (`https://huggingface.co`) | optional, bearer | `author` |
| `hangar` | models (and its download queue) | required | optional, bearer | – |
| `forgejo` | code | required | optional, `Authorization: token` | – |
| `plex` | media | required | **required**, `X-Plex-Token` | – |
| `sonarr` | downloads, wanted | required | **required**, `X-Api-Key` | – |
| `radarr` | downloads, wanted | required | **required**, `X-Api-Key` | – |
| `qbittorrent` | downloads | required | optional, the password (needs `username`) | `username` |
| `seerr` | requests | required | **required**, `X-Api-Key` | – |
| `firefly-iii` | finance (sensitive) | required | **required**, `Authorization: Bearer` (a Personal Access Token) | – |
| `wger` | fitness (sensitive) | required | **required**, `Authorization: Token` (a permanent API key) | – |
| `kavita` | reading | required | **required**, `x-api-key` (the user's auth key) | – |
| `miniflux` | news | required | **required**, `X-Auth-Token` (an API key) | – |
| `web` | – | required | refused | – |

"Refused" means a service of that adapter with a `token_file` does not start: paapeOS never ignores a token in silence. A token file is read on every request, so a rotated token is picked up without a restart; its content never appears in logs or errors.

### What every adapter shares

- **Timeouts.** `[http] timeout_seconds` (5) limits each request; each screen section also has its own limit, so one slow service never holds a page.
- **TLS.** Certificates are checked against the built-in web roots, plus `[http] extra_ca_files`. There is no switch to turn verification off.
- **Redirects.** Followed only to the same host, and never from `https` to `http`, so a token in a header does not reach another host. A redirect that is not followed is an error that says so.
- **Errors.** HTTP 401 and 403 are `unauthorized`, 404 and 410 `not_found`, timeouts `timeout`. A body without the list an API must return (`data`, `items`, `records`, `MediaContainer`) is `invalid`, never an empty list.
- **Paging.** Lists are read page by page up to a fixed number of pages (below), so a large installation is not cut at the first page and a wrong filter cannot make paapeOS read a whole public service.

## prometheus

Machines and filesystems from `node_exporter`; storage pools and disks when their metrics are there.

| | |
|---|---|
| Reads | `GET /api/v1/query` (instant queries) |
| Machines | `node_uname_info`, `up`, `node_cpu_seconds_total`, `node_memory_*`, `node_filesystem_*` |
| Pools | `node_zfs_zpool_state` (`node_exporter`, ZFS collector) or `zfs_pool_health`, `zfs_pool_size_bytes`, `zfs_pool_free_bytes` (`zfs_exporter`) |
| Disks | `smartctl_device`, `smartctl_device_smart_status`, `smartctl_device_temperature`, `smartctl_device_capacity_bytes`, `smartctl_device_power_on_seconds`, `smartctl_device_attribute` (`smartctl_exporter`), or `smartmon_*` (the `smartmon` text-file collector) |
| Without them | No pool or disk metric: the Storage screen leaves those blocks out |

A pool that is not `online` and a disk whose SMART check failed (down), or that has reallocated or pending sectors (degraded), appear under "needs attention" on the overview.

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

## kubernetes

Nodes, workloads, scheduled jobs, storage claims, load balancers and ingresses of a cluster; Longhorn volumes; rolling restarts.

| | |
|---|---|
| `url` | API server. Default: `https://kubernetes.default.svc` (inside the cluster) |
| `token_file` | Bearer token. Default: the pod's service account token |
| `ca_file` | CA of the API server. Default: the pod's service account CA inside the cluster; the web roots with an explicit `url` |
| `discover_ingresses` | List every Ingress host as an app. Default: `true` |
| `longhorn` | Read Longhorn volumes (`longhorn.io/v1beta2`) for the Storage screen. Default: `false` |
| Paging | `limit=500` and `continue`, at most 50 pages per list |

| Resource | API | Shown in |
|---|---|---|
| nodes | `/api/v1/nodes` | Infra |
| deployments, statefulsets, daemonsets | `/apis/apps/v1/...` | Infra (workloads), Agents |
| cronjobs, jobs | `/apis/batch/v1/...` | Infra (scheduled jobs, failed runs), overview |
| persistentvolumeclaims | `/api/v1/persistentvolumeclaims` | Storage (claims of every storage class) |
| services | `/api/v1/services` (only `type: LoadBalancer` is kept) | Network |
| ingresses | `/apis/networking.k8s.io/v1/ingresses` | Network, Apps |
| volumes (Longhorn) | `/apis/longhorn.io/v1beta2/volumes` | Storage |

Every one needs `get` and `list` (`deploy/kubernetes/paapeos.yaml` grants exactly these). A resource the role does not allow shows as failed (HTTP 403) on its own block; the rest keeps working. A scheduled job is failing when its latest failed run is newer than its last success; a failed run that a later success of the same scheduled job made up for is not listed.

Restarting (the only write) patches the pod template's `kubectl.kubernetes.io/restartedAt` annotation, like `kubectl rollout restart`. It needs `patch` on deployments, statefulsets and daemonsets in each namespace listed in `[actions] restart_namespaces`; see [allow the restart action](../how-to/allow-restart.md).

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

## plex

| | |
|---|---|
| Reads | `GET /library/sections`, `GET /library/sections/{key}/all` (count only) and `GET /status/sessions` |
| `token_file` | **Required.** The Plex token, sent as `X-Plex-Token` |

## sonarr, radarr

The two share the same v3 API. `token_file` holds the API key (Settings → General), sent as `X-Api-Key`.

| | |
|---|---|
| Downloads | `GET /api/v3/queue?page=1&pageSize=50` with the series and episode (Sonarr) or the film (Radarr). `totalRecords` gives the total; an item the server flags (`trackedDownloadStatus` other than `ok`) is shown with its message |
| Missing | `GET /api/v3/wanted/missing?page=1&pageSize=20&monitored=true`: monitored episodes or films not on disk, with the total |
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
| People | Only the display name or user name of who asked is kept; e-mail addresses are not |

## firefly-iii

Accounts and balances of a [Firefly III](https://www.firefly-iii.org/) personal finance manager, written from its official API specification, Firefly III API v6.7.8 (`firefly-iii-v6.7.8-v1.yaml`, at [api-docs.firefly-iii.org](https://api-docs.firefly-iii.org/)). Sensitive: a section that shows `finance` admits nobody until its owner names who ([ADR 25](../adr/0025-personal-modules.md)).

| | |
|---|---|
| Reads | `GET /api/v1/accounts?type=asset&limit=100&page=N`, every page up to 20 (`meta.pagination.total_pages`) |
| Token | A Personal Access Token (Options, Profile, OAuth), sent as `Authorization: Bearer`; `Accept: application/vnd.api+json` |
| Shows | Active asset accounts: name, kind (from `account_role`), `current_balance` in `currency_code` with `currency_decimal_places`; a total per currency of the accounts with `include_net_worth`, never converted |
| Exact | Every amount is read as decimal text (`"1234.560000000000"`); a JSON number is refused as invalid. |
| Never | An error names the adapter and what was wrong, never an amount, an account's name or the answer's body. |
| Health | The API specification documents no health route; the service map probes the service's `url`. |

## wger

Body weight and workouts of a [wger Workout Manager](https://wger.de/), written from its official API documentation ([Using the API](https://wger.readthedocs.io/en/latest/api/api.html), REST API v2) and the serializers of wger 2.8. Sensitive: a section that shows `fitness` admits nobody until its owner names who ([ADR 25](../adr/0025-personal-modules.md)).

| | |
|---|---|
| Reads | `GET /api/v2/userprofile/` (only `weight_unit`), `GET /api/v2/weightentry/?ordering=-date&limit=30`, `GET /api/v2/workoutsession/?ordering=-datetime_start&limit=20` |
| Token | A permanent API key (User settings, API key), sent as `Authorization: Token` |
| Shows | The newest weight and its change since the oldest of the 30 newest weighings; the weighings; the 20 newest workouts with their impression (good, neutral, bad). A session's `date` is read when `datetime_start` is absent (wger before 2.6). |
| Exact | Weights are read as decimal text (`"80.10"`), in the profile's unit (`kg` or `lb`), never converted; a JSON number is refused. |
| Never | Workout notes and every other field of the profile are not read. An error names the adapter and what was wrong, never a value or a date. |

## kavita

Titles in progress and libraries of a [Kavita](https://www.kavitareader.com/) reading server, written from its official API description, version 0.9.1.35 (`openapi.json` in [Kareadita/Kavita](https://github.com/Kareadita/Kavita)). Not sensitive: a section that shows `reading` is seen by every reader, people and agents, unless its owner narrows it ([ADR 25](../adr/0025-personal-modules.md)).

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

