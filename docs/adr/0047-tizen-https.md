# 47. HTTPS trust for installed television clients

Status: Proposed

## Context

A signed Tizen web application runs on its own origin. On the tested Tizen 8
television, Chromium rejected a private root supplied through the manifest.
A browser request can also be blocked by cross-origin policy.

## Decision

When the operator supplies the worker files and an HTTPS server, the packer
binds that origin to a dedicated Rust WebAssembly worker. Its TLS client uses
the public WebPKI roots by default or the single CA certificate the operator
explicitly chooses. Hostname and certificate verification are mandatory.
The API accepts only paths on that origin and follows no redirects. It
sends `GET` and `POST`, and `DELETE` for one path alone,
`/api/v1/sessions/{id}`, so that signing the television out ends its session.
Beside what every request carries, the page may choose one header, the
language the answer is wanted in (`Accept-Language`), and only as `en`, `es`
or `pt`.

The native player receives a random, per-playback cookie for a TCP listener
bound to an ephemeral port on 127.0.0.1. The listener accepts only GET and
HEAD on /stream and forwards one byte range over verified TLS to the single
stream named by the server. Only the worker sees the upstream playback
cookie from [ADR 48](0048-media-direct-play.md) on the player side. Dropping
the playback handle terminates the worker.

A package may be made for no server: the television then asks for the address
when it starts. The worker of such a package takes the origin from the page,
for each request, and trusts the public WebPKI roots alone: a root of the
operator's is always bound to one server in the package. The page keeps a
credential apart for each origin and sends it to no other. Before the address
is kept, `GET /healthz` says whether a server is there; it is the only path
outside `/api/` the worker sends.

## Consequences

A television whose house signs its own certificates needs a package made for
that house: the page says so where the address is written.

The optional module requires Tizen worker sockets, DNS and a secure random
source. Repack the application when changing the root or origin. Browser
and Android packages keep their existing transport. The server needs no
cross-origin exception. Public roots are refreshed with the worker build.

## Alternatives

The manifest trust anchor did not enable fetch on the tested device.
Changing the household DNS cannot install a trust anchor on a television.
