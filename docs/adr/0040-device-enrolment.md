# 40. A single-use invitation for the first device

Date: 2026-12-18. Status: proposed. Amended by [ADR 86](0086-signing-in-without-a-token.md) (a new server needs no invitation; a member's may be sent and lasts a day; its page says whom it is for). Amends [ADR 12](0012-remembered-devices.md).

## Context

The first device has no other screen to approve it. An operator can
prepare access on a trusted terminal, but handing the device a reusable
API token also gives it the power to sign in elsewhere.

## Decision

An operator presents their own configured token and chooses a device
label and a human role. The server issues a random 256-bit ticket. Only
its digest and grant live in a bounded, ten-minute, in-memory collection.
The terminal displays the link and a QR encoding the same link.

The ticket is in the link's fragment: `https://…/device/enrol#<ticket>`.
A browser never sends a fragment to a server, so the ticket reaches no
access log, no reverse proxy and no `Referer`, and no answer ever names
it in a `Location`. `GET /device/enrol` is the same page for every
invitation: it spends nothing and reveals nothing (not the label, the
role nor who invited), so a chat's link preview, a mail or antivirus
scanner and a browser's prefetch that fetch it leave the invitation,
whatever headers they send. The page's script, served with the others
under the content security policy (`script-src 'self'`, no inline
script), copies the fragment into the form's hidden field, takes it off
the address and the history entry, and only then enables the button.
Only the button, a `POST /device/enrol` with the ticket in its body,
redeems it and gives a remembered session, then a redirect to `/`. That
`POST` is refused when its `Origin` names another host or its
`Sec-Fetch-Site` is not `same-origin`, and an unknown, spent, expired or
malformed ticket gets the same answer (410). The page carries
`Referrer-Policy: same-origin` and `Cache-Control: no-store`; under
`no-referrer` a browser sends the button's `Origin` as `null`, which is
refused, and a `Referer` never holds the fragment anyway. A native
client posts the ticket to `POST /api/v1/device/enrol` for a device
credential. Both paths consume the same grant atomically. Both use the
existing session store, issuer fingerprint, role checks and revocation.

Each invitation has a short random id, returned with the link and no part
of the ticket. The audit log names it: `device.invite` with the label and
role, `device.enrol` with what redeemed it (a browser or a program), its
rough name and its address as the trusted-proxy rule gives it, and
`device.expire`. Neither the ticket nor the link is ever logged or
audited. The session an invitation opens records the issuing token's
origin as `approved_by` and its address in `approved_from`: it ends when
that token leaves the configuration or is replaced, as the sessions
approved from a page end with their approver. A device a token approves
through the API is tied to the token the same way.

For an existing short code, a configured personal token can approve
through the API under the same role ceiling as the approval screen. It
first sees what asks, as the page shows it (`POST /api/v1/device/lookup`:
kind, name, address, when); `paapeos devices approve` shows that and asks
before approving, unless told `--yes`.
An operator grant requires the operator's own credential. A delegated
session cannot stand in for this proof.

### An invitation for a person (amended for ADR 44)

An operator may name a person of the roster instead of a label and a role,
from `/device/invite?for=<name>` in a browser, or with
`{"person": "<name>"}` and their own token on `POST /api/v1/device/invite`
(`paapeos people invite <name>`). The page asks for the operator's own proof,
the token typed again or a fresh sign-in with the provider, as `/device?for=`
does, and then shows the link and its QR code once, in an answer no cache
keeps. The ticket, the fragment, the ten minutes and the single use are the
same. What differs is the grant: the link **acts as that person for whoever
opens it first**. Its session is bound to their place in the roster, not to
the operator's credential, so it survives the operator signing out. At
redemption the person must still be in the roster with the same role, or the
invitation is spent unused; and they are told in their own notification
centre before the device is let in: a notice that cannot be stored refuses
the redemption and keeps the invitation. A program that redeems it is the
person themselves, not a program of theirs. Single use, the ten minutes, the
operator's proof, the audit record and the notice are the safeguards.

## Consequences

A restart discards unused tickets. Remembered devices survive, so
invitations require persistent session storage. Whoever opens the link
first and presses the button can take the grant. Show it privately.
The page needs its script to read the fragment: a browser without
JavaScript sees the page and a hint, and cannot redeem. The ticket never
travels in an address, so ADR 12's URL rule holds without exception;
still use HTTPS.

## Alternatives

Keeping the ticket in the query and exchanging it at once for a cookie
on a redirect, with no script, was tried first: the first request still
carries the ticket in its address, so a reverse proxy's access log keeps
it. A page that redeems on `GET` unless the request looks like a
prefetch, as first merged, is spent by any preview or scanner that sends
none of those headers. A page that shows what the invitation grants
before the button would tell whoever holds the link who invited and with
which role. Storing pending invitations on disk would extend their
lifetime across restarts without helping an already enrolled device.
