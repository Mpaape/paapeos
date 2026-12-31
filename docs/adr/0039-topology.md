# 39. One lab graph with sourced relationships and five views

Date: 2026-12-17. Status: proposed; amended by [ADR 94](0094-the-network-measures-itself.md): the network measures where its devices are joined.

## Context

A lab can have a single machine, multiple clusters or disconnected sites.
A cable, a workload placement and a DNS answer describe different
relationships. Operators need to know which observations support each
connection and where coverage is incomplete.

## Decision

Build a read-only graph on demand in the application layer. Providers
translate their own APIs into neutral entities and relations. Reuse
existing reads and cache additional observations with provider deadlines.
An agent reports local addresses in its regular sample. Manual wiring
remains available for devices that cannot report their relationships.

Preserve each connection's source and layer. Use exact machine names,
canonical IP addresses, prefixes and normalized DNS names as shared keys.
Scope other resources by provider and local context. Project physical,
logical, compute, applications and storage views from this same graph.
The web UI and exported SVG use one server-side Rust renderer.

## Consequences

The map works without a predefined hierarchy or a subnet scan. Failed
sources can leave gaps even while other sources are current. Independent
providers can observe different instants. Missing data does not establish
a failure or a connection. Operators must avoid conflicting host names
and account for overlapping IP spaces. Readers of Infra can see internal
addresses, so diagrams require the same care as inventory data.

## Alternatives

Maintaining a separate diagram database would duplicate observed state.
Inferring cables from IP prefixes would misrepresent routed or virtual
networks. A browser-only graph would duplicate the projection required
by the CLI, API and MCP.
