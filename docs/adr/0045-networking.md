# 45. Networking: declared probes, throughput and speed tests

Date: 2026-12-19. Status: proposed.

## Context

The Network module describes DNS, filters, firewalls and ways into the
house. It does not measure whether a particular port answers, how much
traffic crosses an interface or how fast a connection transfers data.
The lab topology ([ADR 39](0039-topology.md)) describes relationships
between devices. Measurements have different sources and lifetimes from
those relationships, and a throughput measurement can consume bandwidth
and use a remote server.

## Decision

Networking is a module for viewers and operators, distinct from Network.
It reads three kinds of evidence through neutral ports.

- The server performs TCP connection checks for the hosts and ports the
  operator declares, and HTTP(S) GET checks for declared health URLs.
  These are time-bounded, unprivileged probes. The results name the target,
  say whether it answered and carry the measured latency or the reason it
  could not be measured. There is no automatic network scan.
- The monitoring adapter supplies current receive and transmit rates by
  machine and interface. Totals are meaningful only when the source has
  supplied the measurements they represent. An unknown rate stays unknown.
- A speed test adapter can read a service's existing recent results.
  The optional built-in test uses the operator's explicitly configured
  download and upload endpoints. It transfers bounded amounts of data
  within a time limit and keeps the measured result or failure.

The built-in test is disabled by default. One worker in the server runs
the enabled test at a time, schedules the next run from the last finish
and keeps a bounded history in the state store. Without an on-disk state
path the history is kept in memory for the server run. An invalid or
unreadable history prevents new runs and is reported in the module.
Missed intervals during downtime are skipped. An operator may queue one
immediate run with the audited `networking_speedtest` action; a second
request while one is queued or running is refused. Read-only clients see the schedule
and results through the ordinary module API and presentation blocks.
The endpoints are configured by the operator. Action callers provide no
URLs. HTTP probes and tests follow redirects only on the same origin.
URLs with user credentials, fragments, control characters or backslashes
are refused, and displayed health targets omit queries.

The graph remains under Infrastructure. Both the ordinary pages and
clients using the block API can find Network and Networking by their
separate module identifiers. The configuration and adapter contracts are
in [the reference](../reference/configuration.md#networking) and
[the adapter reference](../reference/adapters.md#speedtest-tracker).

## Consequences

An operator can diagnose declared connectivity and measure throughput
without deploying a separate speed test service. An existing monitoring
or speed test service remains useful as a source of measurements. Active
probes and enabled speed tests generate network traffic from the server.
The measurements reflect that vantage point and the configured endpoints.
The module reports partial or failed readings as such.

## Alternatives

Put every measurement in Network. Its contract already concerns network
configuration and access. Separating the observations preserves that
contract for existing clients.

Require an external speed test service. This is supported as an optional
adapter, while the built-in worker lets a small installation use the same
module with only the endpoints it chooses.

Run a test during a page request. A test can take longer than a page
request and multiple readers could start the same work. The background
worker owns that work and the results outlive any one reader.
