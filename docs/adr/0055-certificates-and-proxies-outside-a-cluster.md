# 55. Certificates paapeOS obtains itself, and proxies outside a cluster

Date: 2026-12-22. Status: proposed. Amends
[ADR 33](0033-certificates-and-reach.md).

## Context

[ADR 33](0033-certificates-and-reach.md) gave the house its certificates
and the reach of each service, with a cluster as the one place both came
from: `cert-manager` issued, ingresses were the routes, and ingress-nginx
was the only proxy whose allow-list paapeOS wrote. Many houses have no
cluster. They run a reverse proxy on one machine, publish a service
through a tunnel, and renew certificates by hand or not at all
([#49](https://github.com/Mpaape/paapeos/issues/49)).

Three things of the base assumed a single source, and are wrong as soon
as there is a second:

- applying and undoing a reach took the first enforcer configured,
  whatever product carried the route;
- a route was linked to a service by its public name only, so a tunnel
  from `wiki.example.org` to `http://192.0.2.10:3000` said nothing about
  the service whose address is `http://192.0.2.10:3000`;
- a firewall's opening was compared with the service's own address only,
  so a forward of port 443 to the proxy, which publishes everything
  behind it, was not mentioned.

## Decision

### Proxies and tunnels outside a cluster

**1. Same ports, one adapter each.** A proxy or a tunnel outside a
cluster is a source of `PublishedRoutes`, and of `ReachEnforcer` when its
product has a way to write an allow-list that can be taken back whole. A
tunnel is observed, never changed. Where the product holds the change only
until it loads its own file again, the plan says so before it is written,
and the comparison shows the service open again after.

**2. The enforcer is the one of the routes' own source.** Applying a
reach picks the enforcer whose source reported the routes that lead to
the service. No route known refuses with `routes_not_known`; routes of
several sources refuse with `several_sources`, because closing one door
says nothing about the other; a source with no enforcer refuses with
`proxy_not_supported`. A source of routes that could not be read refuses
with `routes_not_known` before any plan is asked for: the service may stay
open through it. So does a route, or a silent source, that a rule keeps the
caller from seeing (ADR 49); the answer does not say which. A firewall that
could not be read refuses nothing, because nothing is written there. The change kept while it is checked
(`exposure/pending`) names its source, and only that source puts it back,
after a restart too. If that source is no longer configured the change
stays kept and no new one is written, instead of undoing it in another
product. A record kept by an earlier version names none and goes to the
first enforcer, the only one there was.

**3. A route says where it sends.** `Route.backends` holds `host:port`.
It is matched with the host **and** the port of a service's address,
never the host alone: one machine runs many services. `localhost` is the
proxy's machine, not paapeOS's, so it matches nothing; an adapter that
knows the machine writes the machine's address.

**4. An opening to a proxy is an opening to what is behind it.** A
firewall opening that arrives at an address of a route publishes every
service the route leads to, through the firewall. When both sides name a
port the two must agree; a port that is not known is not taken for a
closed one. A proxy that lets only the house in, and sees each client's
own address, still holds, so its services are not counted.

**5. The proxy trap stays.** An allow-list is written only where the proxy
is known to see the client's address (ADR 33, 11). A proxy outside a
cluster cannot tell, so the owner states it; not stated is not known, and
refuses.

### Certificates paapeOS obtains itself

**6. An ACME client of paapeOS's own.** This supersedes the default of
ADR 33 that there is none. It is for houses without a certificate
controller that own a public domain, and is off until configured. It
proves control of the domain with a DNS record only, so nothing in the
house is opened to obtain a certificate. A cluster keeps its controller;
paapeOS reads that one as before.

**7. The keys it holds are in files only.** An ACME client holds two kinds
of private key: its account's and each certificate's. They are files only
the server's user can read, under its state directory, and are never in
the internal store, a log, an answer of the API or the audit log. The
credential for the DNS provider follows the rules of every other secret of
the configuration.

**8. The house authority's key is still never held.** Point 3 of ADR 33
stands: paapeOS does not read, store or return it, and is not a
certificate authority. A stolen certificate key speaks for the names of
one certificate until it ends; a stolen authority's key speaks for any
name to every device that trusts it.

**9. paapeOS writes the files and runs no command.** It does not reload
the proxy, and does not serve HTTPS itself. Each proxy picks its files up
in its own way, which the how-to says.

How it is built:

- One `[[services]]` entry of the adapter `acme` is one certificate, with an
  account of its own. The library is `instant-acme`, over the HTTP client
  every adapter shares, so `[http] extra_ca_files` also covers a house's own
  ACME server and there is no second TLS stack.
- It starts with the staging directory of Let's Encrypt, and says so. A
  first configuration is usually wrong somewhere, and the limits of the real
  one last a week.
- The new key and chain are written whole beside the old ones and renamed,
  key first. A chain that waits alone means the server stopped between the
  two renames, and the next pass finishes it. The pair is checked before: the
  certificate is of that key and has every name asked for.
- It renews after two thirds of the certificate's life, whatever its length,
  so certificates of a few days work. One whose renewal is planned no longer
  counts as "ends soon".
- Each try is written down before it is made, with the moment before which
  there is no other: an hour, doubling to a day. A server that restarts in a
  loop does not use up the authority's limits. An operator who asks is not
  made to wait.
- A record it could not remove from the zone is reported, and does not cost
  the certificate.
- The authority's renewal window (RFC 9773), external account binding and
  revocation are left out until somebody needs them.

### The iPhone profile

**10. Signed with a certificate the phone already trusts.** The profile
of `/trust` can be signed (CMS) with a certificate and key the owner
names, such as one from ACME. Signed by the house's own authority it would
still read as not verified, because the phone learns to trust that
authority from this very profile. Without a signer it is served unsigned,
as today. The signature says who made the profile; it does not replace
comparing the fingerprint (ADR 33, 6).

How it is made:

- The profile goes inside a CMS `SignedData` (RFC 5652) with the
  certificate and its intermediates, without the root. The structures come
  from the crate `cms`, pinned to a release candidate because the stable one
  needs older versions of crates the project already has. The signature
  comes from `rustls`, so there is no new cryptography.
- RSA and ECDSA (P-256, P-384) keys are taken. No source we found confirms
  that iOS accepts ECDSA here, so the guide recommends RSA.
- The key is read for each signature and not kept. No error repeats what its
  file holds.
- The signed profile is kept, since anyone may ask for it: for an hour, never
  past the end of the certificate that signed it, and only for the authority
  it was made for. When it could not be signed, the next try is a minute
  later.
- An authority's own certificate is refused as the signer: paapeOS does not
  hold the key of the house's authority (ADR 33). So is one out of date.
- When it cannot be signed, the unsigned profile is served and the
  Certificates screen says why. A device that could not install anything
  would be worse off than one that is told the profile is not verified. The
  public page says only that it is not signed.

## Consequences

- A house without a cluster gets the same answers: what is published, by
  what, and a certificate no device warns about.
- Houses that forward a port to their proxy see findings they did not see
  before, one for each service behind it that is not declared `internet`.
  They were published all along.
- paapeOS now holds private keys, so its state directory and its backups
  are worth more to a thief than before.
- A service behind two proxies cannot have its reach applied by paapeOS
  until one route is removed.
- A change that could not be put back blocks new ones while its source is
  missing from the configuration.

## Alternatives

- **Apply through every enforcer that has a route.** Two products would
  have to be written, checked and undone as one; when half of it fails
  the house is left in a state nobody asked for.
- **Match a backend by host alone.** Simple, and wrong on the machine that
  runs ten containers: one published service would mark all ten.
- **Leave certificates to an external client.** Still possible: the
  `certificate-files` adapter reads what another tool wrote. It leaves the
  house with one more thing to install and watch.
- **The HTTP or TLS challenge.** They need the house reachable from the
  internet, which is what ADR 33 set out to avoid.
- **paapeOS as its own authority.** Rejected in ADR 33 for a reason that
  has not changed: the most valuable key of the house, in a server that
  faces every device.
