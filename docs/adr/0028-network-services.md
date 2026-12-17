# 28. Network services: product-neutral ports, confirmed actions, nothing exposed by itself

Date: 2026-12-17. Status: proposed.

## Context

Until now the Network module only compared what each DNS server answers
and listed the cluster's load balancers and routes. The services that make
a lab's network what it is live elsewhere, each in its own web interface:
a DNS filter that blocks ads (AdGuard Home, Pi-hole), a way in from outside
(a mesh such as Headscale, a WireGuard tunnel), a firewall (OPNsense), DHCP
and certificates. A person should see them in one place, in plain words,
and do the few things they do often (pause filtering, add a name, let a new
phone in) without opening five consoles.

These services are dangerous in two ways. A change can cut the lab off or
open it to the internet. And they see what people do: a DNS filter's query
log is a list of every site every device visited.

## Decision

1. **One port per kind, in the core; adapters per product.**
   `paapeos_core::network` holds the types and the ports, named after what
   they do, never after a product: `DnsFilter` (state, counts, top blocked
   names, local records, allow and block lists, leases), and, in the same
   module as they arrive, `AccessPath` (an overlay, mesh, onion or tunnel:
   its peers, enrolling and revoking a device, and a probe that says why it
   cannot work) and `Firewall`. Each adapter in
   `paapeos_providers::network` is written from the product's own API
   documentation, whose version its file names, and is tested against a
   fake server inside the tests.
2. **Sources side by side.** Each `[[services]]` entry of such an adapter
   is a `Source`: its id, its name, its port. Two filters, or a mesh and a
   tunnel, are listed together; every action names its source by id.
3. **Calm screens.** The Network screen opens with one sentence, the worst
   thing first ("Filtering is paused on Home DNS", otherwise "Everything is
   being filtered"), then one row per source. Details are a place of their
   own (`Target::NetworkFilter`), opened on demand, with what can be done
   there for an operator.
4. **Every action is one `NetworkAction`**, taken by one use case
   (`Service::network_act`) whoever sends it: the JSON route
   (`POST /api/v1/network/actions`), the screen's commands (`network`,
   `network_form`), the action `network_act` of the catalog (ADR 23), from
   which the MCP tool comes, and `paapeos net`. The use
   case throttles the caller (the restart's limit), refuses (and audits)
   anyone who is not an operator, an action the caller did not confirm
   (`"confirm": true`; on a screen, the button's confirmation or sending
   the form), an unknown source, and a name or address that is not plain
   (checked in the core, before an adapter builds a rule or a path from
   it). It then writes `requested` to the audit log before anything
   changes, and the result after.
5. **Nothing opens the lab by itself.** No action of this module opens a
   port or publishes a service. Whatever would make the lab reachable from
   outside is named as such where it is offered and is off until the owner
   turns it on in the configuration.
6. **Query logs stay with the operator who asked.** Per-client history is
   not part of any read of the module. One port method (`queries`) is read
   by one route, off by default (`[network] query_log = false`), for
   operators only, each read audited with the source's id alone. Queries
   never reach `/context.md`, an MCP tool, the server's log or the audit
   log's text; the context for agents gets each filter's state and counts.
   Tests check each of these.
7. **Firewall changes only where the product can undo them.** A change to a
   firewall can lock its author out. paapeOS proposes a change as a diff
   and applies it only where the product's API rolls it back by itself
   unless the caller confirms, within a time limit, that the network still
   works. Where the API cannot, paapeOS reads and does not change. The
   first firewall adapter, OPNsense, had such an API (a savepoint, then
   an apply that rolls back after 60 seconds unless cancelled) until 26.1;
   26.7, the current release, removed it. So `Firewall` is a read-only
   port in this release: zones, rules, port forwards, leases and
   certificates, and what is open to the outside worked out from them in
   the core (`firewall::exposure`).
8. **Remote access is off until the owner turns it on.** Enrolling a
   device gives it a way in from anywhere, so `EnrolDevice` is refused
   unless `[network] remote_access = true`; revoking is always allowed.
   The configuration an enrolment gives back (a private key, a
   pre-authentication key) is returned once in the answer and nowhere
   else: not stored, logged or audited (`Enrolment`'s `Debug` hides it),
   and the catalog's action refuses to enrol, so it is never kept in an
   operation nor enters an agent's context. The probe says in plain words why a way in cannot work from
   outside (no known address, a name that does not resolve, a private
   address, carrier-grade NAT, an address the internet does not route).

## Consequences

- A product is one file in `paapeos-providers` and one entry in the
  registry; the core, the screens and every front end stay as they are.
- A source an adapter cannot fully serve says so: a filter without DHCP has
  no leases section, an AdGuard Home rule paapeOS did not write is kept and
  not shown as a name on a list.
- Pi-hole sessions are few (16 by default), so the adapter signs in and
  out for each operation instead of keeping one; it costs two requests.
- AdGuard Home replaces its whole list of user rules in one call, so the
  adapter changes it one call at a time, and keeps every rule it does not
  understand where it was.
- An agent can pause filtering or allow a name for its owner, and can read
  the state, but it cannot read what anyone browsed, nor enrol a device.
- Headscale's `/api/v1` is frozen in 0.30 and to be removed in 0.33; the
  adapter will need its `/api/headscale/v0` then. wg-easy calls its API
  unstable; the adapter is tied to 15.x.
- A firewall in this release is read only. When a product's API offers a
  rollback again, changes come as a proposal shown as a diff, applied with
  confirmation, and rolled back by the product unless confirmed in time.

## Alternatives

- **One generic "network service" port with free-form operations.** Shorter
  to write, but every front end would have to know each product's words,
  which ADR 3 forbids.
- **Keep a Pi-hole session open.** Fewer requests, but a session held by a
  server that restarts often uses up the Pi-hole's seats.
- **Firewall changes with a rollback of paapeOS's own** (remember what was
  changed, undo it when the caller does not confirm). Rejected: if the
  change cut paapeOS off from the firewall, its undo would never arrive;
  only the firewall itself can roll back safely.
- **Show the query log to viewers, or to agents, when it is on.** It is the
  most private data the lab holds; one operator reading it on purpose is the
  only use that needs it.
