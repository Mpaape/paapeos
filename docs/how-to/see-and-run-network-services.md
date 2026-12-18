# See and run the lab's network services

The Network page brings the lab's DNS filters, ways in from outside and
firewalls together, each from its own product's API
([ADR 28](../adr/0028-network-services.md)). It opens with one sentence
("Everything is being filtered", "2 devices connected", "Nothing is open to
the outside"), then a row per service; a service's details open on demand.

## 1. Declare the services

Each is a `[[services]]` entry; several of a kind sit side by side, named by
their `id`. Credentials live in files only the server's user can read
(`chmod 600`), never in the configuration.

```toml
[[services]]
id = "dns"
adapter = "adguard-home"          # or "pihole" (Pi-hole 6)
url = "http://192.0.2.53:3000"
token_file = "/etc/paapeos/adguard-password"
[services.options]
username = "paapeos"

[[services]]
id = "mesh"
adapter = "headscale"             # or "wg-easy" (wg-easy 15)
url = "http://192.0.2.60:8080"
token_file = "/etc/paapeos/headscale-api-key"
[services.options]
user = "family"
public_url = "https://vpn.example.org"

[[services]]
id = "edge"
adapter = "opnsense"              # read only
url = "https://192.0.2.1"
token_file = "/etc/paapeos/opnsense-apikey.txt"
```

A tailnet of Tailscale's own service is read, never changed: who is in and
online, the subnets and exit nodes each device offers and whether they are
approved, when each device's key ends, and the tailnet's own keys. It needs
no `url`; give it a read-only API access token, or an OAuth client's secret
with its id:

```toml
[[services]]
id = "tailnet"
adapter = "tailscale"
token_file = "/etc/paapeos/tailscale-api-token"
```

`paaped --check` refuses an entry with a missing option or token. Every
adapter's calls and the product version it was written for are in
[the adapters reference](../reference/adapters.md).

## 2. Act, as an operator

From the Network page, `paapeos net`, `POST /api/v1/network/actions` or the
MCP tool `network_act`:

- pause filtering for 1 to 1440 minutes (it comes back by itself), or resume;
- add or remove a local record (a name answered with an address of the lab);
- allow, block or unlist a name;
- take a device out of a way in.

Each asks first (a confirmation on the page, a question in the terminal,
`"confirm": true` in the API), is audited with your name, refusals included,
and counts towards the limit of actions a minute that restarts share.

## 3. Let a device in (off by default)

A new device can reach the lab from anywhere, so letting one in is refused
until you allow it (a Tailscale tailnet is read only: let devices in from
Tailscale itself):

```toml
[network]
remote_access = true
```

Then open the way in on the Network page and fill in "Let a device in", or
run `paapeos net enrol mesh ana-phone`. Its configuration (a WireGuard file
with its private key, or a `tailscale up` command with a key that works once,
for an hour) is shown **once**, as text and as a QR code. paapeOS keeps no
copy and writes no key to its log or its audit log; an agent cannot enrol a
device. If the page says a way in cannot work from outside (a private
address, carrier-grade NAT), fix that first: no device would connect.

## 4. Query logs (off by default)

What each device asked a DNS filter for shows what people browse. To let
operators read it:

```toml
[network]
query_log = true
```

Then `paapeos net queries dns` or `GET /api/v1/network/filters/dns/queries`.
Each read is audited (with the filter's id, not the queries). Queries never
reach the context for agents, the MCP tools, the server's log or the audit
log.

## Firewalls

paapeOS shows a firewall and does not change it: what is open to the
outside, in sentences, its certificates (and which end within 30 days), its
zones, rules, port forwards and DHCP leases. Changes stay in the firewall's
own interface, because OPNsense 26.7 has no automatic rollback in its API
for a change that cuts you off.
