# 40. A single-use invitation for the first device

Date: 2026-12-18. Status: proposed. Amends [ADR 12](0012-remembered-devices.md).

## Context

The first device has no other screen to approve it. An operator can
prepare access on a trusted terminal, but handing the device a reusable
API token also gives it the power to sign in elsewhere.

## Decision

An operator presents their own configured token and chooses a device
label and a human role. The server issues a random 256-bit ticket. Only
its digest and grant live in a bounded, ten-minute, in-memory collection.
The terminal displays the link and a QR encoding the same link.

A browser that opens the link is answered at once with a redirect to
`/device/enrol` without the ticket, which waits in an `HttpOnly`,
`Secure`, `SameSite=Lax` cookie sent to that path only, for the lifetime
of the invitation. The browser's history then keeps the clean address,
no `Referer` carries the ticket, and neither the page nor its button
writes it. The page is shown what the invitation grants (the
label, the role, who invited it) and a button. Opening it spends
nothing: a link preview, a mail or antivirus scanner and a browser's
prefetch fetch the page and leave the invitation, whatever headers they
send. Only the button, a `POST` from the same site, redeems it and gives
a remembered session, then a redirect to `/`. A native client posts the ticket for a device
credential. Both paths consume the same grant atomically. Both use the
existing session store, issuer fingerprint, role checks and revocation.
Issuance and redemption are audited without the ticket or URL.

For an existing short code, a configured personal token can approve
through the API under the same role ceiling as the approval screen.
An operator grant requires the operator's own credential. A delegated
session cannot stand in for this proof.

## Consequences

A restart discards unused tickets. Remembered devices survive, so
invitations require persistent session storage. Whoever opens the link
first and presses the button can take the grant. Show it privately.
The browser entry point is a narrow exception to ADR 12's URL rule: the
ticket travels in the query of one request, the first. Use HTTPS and
suppress query logging for `/device/enrol` at every proxy; the server
forbids caching and sends no referrer from that page.

## Alternatives

A short code alone still needs a second interaction. A URL fragment
would hide the ticket from the transport logs too, but the page would
need a script to read it, and paapeOS writes no script for its pages;
the cookie keeps the link working in any browser, a phone's included,
with nothing installed. Storing pending invitations
on disk would extend their lifetime across restarts without helping an
already enrolled device.
