# Certificates the house trusts, and services that stay in the house

Two requests of one owner, answered together because they share one
threat: an authority a device trusts, and a service someone can reach,
are both ways into the house. The decision is
[ADR 33](../adr/0033-certificates-and-reach.md); the steps are in
[trust the house](../how-to/trust-the-house.md) and
[keep services in the house](../how-to/keep-services-in-the-house.md).

## Why warnings matter

A browser's certificate warning is the one signal that someone is
between a person and a site. A house whose own pages always warn teaches
everyone in it to click through, and a warning that means something is
then clicked through too. So paapeOS treats every warning as something to
look at, and says why it happens: the proxy's placeholder certificate (a
route with no certificate of its own), a certificate for another name,
one that ended, a self-signed one, or an authority the device does not
trust yet.

## Two ways to issue

**ACME with a DNS challenge** needs a public domain and gives
certificates every device already trusts. The challenge is a DNS record,
so nothing in the house is opened to the internet to obtain them. Their
names are published in certificate transparency logs, which is a cost
some owners do not accept for internal names. A cluster's certificate
controller does it; without a cluster paapeOS can, with the adapter `acme`
([ADR 55](../adr/0055-certificates-and-proxies-outside-a-cluster.md)). It
then holds the key of that certificate, in files, but of no authority.

**An internal authority** needs nothing public, and needs every device to
trust it once. That trust is wide: a device that trusts an authority
accepts what it issues for any name. Name constraints, a field of the
authority's own certificate, limit it to the house's names and networks;
modern clients honour them, and the tests check that `rustls` refuses a
certificate for a bank's name from a constrained house authority. An
authority without them is listed as something to look at.

paapeOS issues nothing itself and never holds an authority's private
key, the most valuable secret in the house: a cluster's certificate
controller, or whatever tool the owner uses, keeps it.

## The chicken and the egg

A device that does not trust the house yet fetches the authority over a
connection it cannot check. Someone on the path could hand it their own.
There is no way around this without a second channel, so paapeOS gives
one: the authority's SHA-256 fingerprint, shown on the Trust page (as
text and a QR code), on the Certificates page of every signed-in device,
on the page that approves a new device's sign-in, and by
`paapeos trust status`. The command line compares by itself when the
person is signed in; a person who installs on a phone without comparing
is not protected, and the threat model says so.

## Reach: declared, observed, compared

Every service is `house` unless the owner says otherwise. What reaches it
is observed through the same neutral, read-only ports as everything else:
reverse proxy and tunnel routes, node ports and load balancers, the
firewall's openings, and the service's own page. The comparison is a pure
function in the core, so every front end and every test agrees on it.

What paapeOS cannot read is **not known**, a state of its own. A service
behind a proxy paapeOS does not read is not shown as safe; the summary
says how many are not known.

A route is linked to a service by its name, or by where it sends: a
tunnel to `http://192.0.2.10:3000` is linked to the service with that
address. The port counts as much as the host, because one machine runs
many services. A route that sends to `localhost` means the proxy's own
machine, which paapeOS does not guess.

A port forwarded to a reverse proxy publishes every service behind that
proxy, not only the one it was opened for, so each of them that is not
declared `internet` is listed. The exception is a proxy that lets only the
house in and sees each client's own address.

## Applying, carefully

Writing a network policy can cut a service off for everyone, the
opposite of what the owner asked. So applying is off by default; the
exact change is shown first; after writing it paapeOS checks that the
service and paapeOS itself still answer, and puts every object back as it
was when one does not.

The change is written by the source that reported the route, never by
another product, and only that one puts it back, after a restart too. A
service with routes of two sources is refused: closing one proxy would
leave the other open
([ADR 55](../adr/0055-certificates-and-proxies-outside-a-cluster.md)).

An address allow-list in front of a proxy is only as good as the address
the proxy sees. A load balancer that rewrites the source makes every
client look like a node of the cluster; an allow-list of house networks
then lets everyone in. paapeOS refuses to write one unless it saw that
the client's address is kept.
