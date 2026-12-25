# 33. Certificates the house trusts, and services that stay in the house

Date: 2026-12-17. Status: proposed, amended by
[ADR 55](0055-certificates-and-proxies-outside-a-cluster.md): an ACME
client of paapeOS's own, and proxies outside a cluster, and by
[ADR 86](0086-signing-in-without-a-token.md): the page that precedes the
browser's warning is served over http, without a fingerprint.

## Context

The owner asked for two things together.

1. **No HTTPS warnings in the house.** Internal services present
   certificates no device trusts (a proxy's self-signed default, an
   internal authority nobody installed, one that expired), so people learn
   to click through warnings, which is the habit an attacker needs.
2. **Services reachable from the local network only, unless the owner
   says otherwise.** Some services may later be opened through a VPN or a
   tunnel; that must be a deliberate, visible choice per service, and
   nothing that works today may stop working.

What is true today: paapeOS reads the certificate each service presents
and the extra authorities of `[http]` (ADR 30), lists a cluster's
ingresses and load balancers, and reads ways in, VPN peers and a
firewall's openings through neutral, read-only ports (ADR 28). Nothing
says *who may reach* a service, nothing compares that with what is
published, and no device is helped to trust the house's authority.

The two requests share one threat: a certificate authority a device
trusts, and a service someone can reach, are both ways into the house.

## Decision

### Part 1: certificates

**1. Who issues is a neutral port.** `paapeos_core::exposure::certs`
holds `CertificateIssuer`: an issuer reports its kind, the public
certificate of its authority when it has one, and the certificates it
issued (names, end, renewal time, ready). Two kinds:

- **Internal authority** (`internal`): the house's own authority, read
  through an adapter: a cluster's certificate controller (`cert-manager`,
  its `Certificate` and `ClusterIssuer`/`Issuer` resources), or files on
  disk (`certificate_files`). Every device must install the authority
  once. It fits names that exist only in the house (`*.home.example.org`
  served from 192.0.2.0/24) and houses with no public domain.
- **Public certificates through ACME with a DNS challenge** (`acme`):
  when the owner has a public domain, a public authority issues
  certificates for internal names, proving control of the domain through
  a DNS record, so nothing needs to reach the house from outside and
  nothing is installed on any device. It fits whoever owns a domain; the
  names appear in public certificate transparency logs, which the screen
  says. In this version paapeOS *reads* such an issuer through the
  certificate controller; it does not run an ACME client itself.

The screen and `docs/how-to/trust-the-house.md` say plainly which fits:
a public domain, use ACME with DNS; otherwise, an internal authority and
"Trust this device" on each device.

**2. An internal authority may not speak for the internet.** An authority
a device trusts can issue a certificate for any name, a bank's included,
unless its own certificate carries **name constraints** (RFC 5280,
4.2.1.10) that limit it. paapeOS reads the authority's certificate and
judges its constraints against the house's names and addresses
(`[exposure] house_domains`, `house_networks`):

- `limited`: critical constraints that permit only house names and
  addresses;
- `missing`: none, so it could impersonate any site; a warning, with how
  to reissue;
- `wider`: it permits names or networks that are not the house's;
- `not_critical`: present but not marked critical, which some clients
  ignore;
- `not_known`: no house names declared, so nothing to judge against.

The warning links to how to **reissue the authority with the same key**:
a new certificate with the same subject and the same public key, now
carrying the constraints, so certificates already issued still chain to
it and devices that trust the old one keep working until they install the
new one. Tests build authorities with `rcgen` and check with `rustls`
what a client does: a leaf inside the constraints is accepted, one
outside (`bank.example.net`, an address outside 192.0.2.0/24) is refused.

**3. The authority's private key is never read, stored or returned.**
The cluster adapter reads `Certificate` and issuer resources, never a
`Secret`; the authority's public certificate comes from a file the owner
names (`authority_file`), or from a `ConfigMap` they name (a trust
bundle). The files adapter reads certificate blocks only; a file that
holds a private key is refused, and its content is dropped at once,
never kept, logged or returned. Tests check both.

**4. Watched.** Each issued certificate's end and renewal time are shown;
one that ends within 14 days, or whose renewal time has passed, is a
finding. Each internal address (every `https` service of the registry)
is checked for what it really serves, with the handshake of ADR 30 that
sends nothing: `valid`, `wrong_name`, `expired`, `self_signed_default`
(the placeholder certificate of a reverse proxy: Traefik's, ingress-nginx's,
Caddy's local), `self_signed`, `unknown_authority`, `no_tls`, `unreachable`.
The check trusts the public roots, `[http] extra_ca_files` and the
internal authority's certificate.

**5. Trust this device.** One page, `/trust`, detects the system from
the browser and gives the one right step, the others behind "Other
systems":

- iPhone, iPad and Mac: a configuration profile
  (`/trust/house.mobileconfig`) with the authority, then the two taps in
  Settings it needs (install, then turn on full trust);
- Android, Windows and Linux: the certificate (`/trust/house.crt`) with
  the exact steps of that system;
- Linux, macOS and Windows with the command line:
  `paapeos trust install` / `remove` / `status`, into the system store
  (Debian, Fedora, Arch, openSUSE and Alpine anchors; the macOS System
  keychain; the Windows Root store), with `--dry-run` that prints every
  step, an undo of the steps already taken when one fails, and a store
  that says so when the system has none paapeOS knows.

The page is public, because a device that does not trust the house yet
cannot sign in comfortably; it gives only public certificate data, drawn
as one card like the sign-in page, without the lab's navigation. The
public routes read the issuers alone (cached), never ask a service.

`paapeos trust` records each authority it installs in the user's data
directory; `remove` takes out every recorded one and only those, showing
their fingerprints first. The file macOS and Windows read before trusting
it is created new, in a directory only its user can read.

**6. The chicken and the egg.** A device that does not trust the
authority fetches it over a connection it cannot verify, so someone on
the path could hand it another authority. paapeOS does not pretend
otherwise. The page shows the authority's SHA-256 fingerprint, as text
and as a QR code, to compare through another channel: the Certificates
page of a device that is already signed in, or `paapeos trust status` on
a trusted machine. `paapeos trust install` fetches the certificate, then
asks the signed-in session for its fingerprint (only over verified
`https`: over plain `http` the answer proves nothing), and refuses when
they differ; it then shows the fingerprint and asks the person to confirm it
(or takes `--fingerprint`). The threat model says what remains: a
person who confirms without comparing is not protected.

### Part 2: who may reach a service

**7. Every service has a declared reach.** `house` (the default: the
local network only), `vpn` (also devices of the house's VPN) or
`internet` (anyone, behind sign-in). A declaration is a record of the
internal store, not a key of the file: who made it, when, why, and an
optional end date after which it counts as `house` again. Every service
of the registry without a record is `house`.

**8. Observed, read only, through neutral ports.** `PublishedRoutes`
(the routes of a reverse proxy or a tunnel: hosts, whether they are
public, whether sign-in is in front, an address allow-list, whether the
client's address is preserved), the ways in and peers of ADR 28, the
firewall's openings of ADR 28, and a probe of each service's address
(answers without sign-in, looks like an administration page, a password
field over plain `http`). A route also says which forward authentication
it asks, whether it answers over TLS and whose requests it may take
without naming them, so that the sign-in of an application can be told
([ADR 85](0085-forward-authentication.md#what-is-seen)). The cluster adapter reads `Ingress` objects and
their annotations, and the `Service` of the ingress controller for its
`externalTrafficPolicy`.

**9. Compared in the core, never drawn safe when not known.**
`exposure::compare` takes declarations and observations and gives
findings, each with its evidence and the correction next to it:

- `published_beyond`: a route, a tunnel or a firewall opening publishes a
  service further than its declared reach;
- `open_without_sign_in`: it answers on every interface (a node port, a
  load balancer) without sign-in;
- `admin_without_sign_in`: an administration page answers without
  authentication;
- `credentials_over_http`: a page asks for a password over plain `http`;
- `no_sign_in_in_front`: opened to `vpn` or `internet` without sign-in in
  front;
- `ended`: an opening whose end date has passed and is still published.

`not_known` is a state of its own: a service whose routes could not be
read, or with no source of routes at all, is listed as *not known*,
never as staying in the house, and the summary says how many.

**10. Applying a reach is an action, off by default.** `exposure_apply`
in the catalog (ADR 23), refused unless `[exposure] apply = true`, for
operators, confirmed, throttled and audited before and after. Through an
`ReachEnforcer` port; the first adapter writes a cluster's
`NetworkPolicy` (traffic to the service's own ports only from the house's
networks, the ingress controller's namespace, the service's own namespace
and those of `[exposure] allow_namespaces`) and ingress-nginx's
allow-list annotation, marked as paapeOS's. It:

1. refuses before anything is shown when paapeOS's own address
   (`[server] public_url`) is not known, the reach is wider than the one
   declared, the declarations or the routes cannot be read, the proxy is
   not ingress-nginx, an allow-list or a policy is there that paapeOS did
   not write (it never changes or removes one), an ingress leads to
   several services or a service is behind several ingresses, or the
   service's pods use the machine's network;
2. shows the exact change first (a dry run answers the objects as they
   would be written, and the current ones), and who loses access;
3. asks each check once before writing, then keeps the change in the
   store, and writes it, in a task of its own: a caller that gives up does
   not stop the check or the undo;
4. checks that what had to keep working still answers: the service's
   address and paapeOS's own, from the house. A server error, no answer,
   or a 401, 403 or 404 that was not there before counts as broken;
5. undoes by itself, putting every object back as it was, when one
   check fails, and records `undone` with the failed check. A change a
   stopped server left unchecked is put back at its next start.

**11. The proxy trap.** An address allow-list on a proxy is only as good
as the address it sees. Behind a load balancer that rewrites the source
(`externalTrafficPolicy: Cluster`, a NAT, a tunnel), every client looks
like a node of the cluster, so an allow-list of house networks lets the
whole internet in, or locks everyone out. The adapter refuses to apply an
address allow-list unless it observed that the client's address is
preserved (`externalTrafficPolicy: Local`, or the proxy protocol), and
says why. "Not known" refuses too.

**12. Opening is deliberate.** Declaring `vpn` or `internet`
(`exposure_declare`) needs an operator, `confirm: true`, a reason, and
sign-in in front of the service (observed on its route, or the service's
own sign-in seen by the probe); it records who, when and the reason, can
carry an end date, and is audited. Going back to `house` needs only an
operator. No declaration changes the network by itself: it changes what
the comparison expects, and what `exposure_apply` writes.

### Screens

Built in the use case as blocks (ADR 19):

- **Security** (`Target::Security`): one sentence, "Everything stays in
  the house" or "2 things to look at", then the list (findings, then
  what is not known), then one service's detail (`Target::SecurityService`)
  with the correction next to each finding, and the actions for an
  operator.
- **Certificates** under settings (`SettingsPart::Certificates`), now:
  the state, the authority (fingerprint, constraints, end), the issued
  certificates, what each address serves, and "Trust this device".

In the classic pages, the shell, `paapeos security` and `paapeos trust`,
the terminal interface, the API (`/api/v1/security`, `/api/v1/trust`) and
MCP (`security` read tool; the two actions as generated tools), in
English, Spanish and Portuguese.

### Defaults taken without asking (recorded here)

- `house` for every service; `[exposure] apply = false`.
- House names are declared in the file (`house_domains`,
  `house_networks`), never guessed: guessing would make "limited" mean
  whatever paapeOS happened to see.
- 14 days for "ends soon", the same as the firewall's certificates.
- The trust page is public; the fingerprint is its defence.
- No ACME client in paapeOS in this version: it would need credentials
  for each DNS provider, which belong to the certificate controller.
- Only the cluster has an enforcer, and only ingress-nginx's allow-list
  is written; other proxies are observed, not changed, and their
  annotations narrow nothing.
- An apply needs `[server] public_url`, to check paapeOS still answers.

## Consequences

- The owner sees in one sentence whether anything leaves the house, and,
  for each thing, the correction next to it.
- Nothing that works today stops working: declarations change no
  network, applying is off by default, and an applied change that breaks
  a check is undone by itself.
- An internal authority without name constraints is called out as the
  risk it is, with a way to fix it that does not break any device.
- More observation means more permissions: the cluster role gains `list`
  on `networking.k8s.io` `networkpolicies` and on cert-manager's
  resources, and, only where applying is wanted, `create`, `patch` and
  `delete` on network policies and `patch` on ingresses, in a separate
  role the owner grants on purpose.
- A check "from the house" is made from the paapeOS server; a service
  reachable from there but not from a phone on another VLAN is a case it
  cannot see, which the how-to says.

## Alternatives

- **paapeOS as its own certificate authority.** It would hold the
  authority's private key, the most valuable secret in the house, in a
  server that faces every device. Rejected; the controller that issues
  keeps it.
- **A reach in `[[services]]` of the file.** Visible in git, but opening
  a service would need an edit and a restart, and nothing would record
  who opened it or when it ends.
- **Apply reach without a check after.** Simpler, but a policy that
  blocks the proxy would cut the service for everyone, which the owner
  ruled out.
- **Trust on first use for the CLI.** Convenient, but it accepts exactly
  the authority an attacker on the path would hand out.
