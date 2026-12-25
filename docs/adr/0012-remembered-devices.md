# 12. Remembered devices, and signing in from another device

Date: 2026-12-15. Status: proposed. Amended by [ADR 40](0040-device-enrolment.md) and [ADR 86](0086-signing-in-without-a-token.md) (a verification code is compared, no proof is typed again, a request lasts five minutes, a browser let in is remembered, one that signs out is locked and comes back with one button, and a new device has less on its first day). Amends [ADR 4](0004-actions-with-tokens-and-audit.md) (sessions survive a restart).

Released with paapeOS 0.9.1 as ADR 9. That number was also taken by [ADR 9](0009-machine-pool-and-scheduler.md), the machine pool, on the main line, so this record became 12 when the two lines met (paapeOS 0.10.0). Its text is unchanged but for one paragraph added then, marked below, which says that the pool's machines hold no session.

## Context

ADR 4 exchanges an API token for a session cookie, and keeps sessions in memory: they end after `[auth] session_hours` and on every restart. On a phone that is the wrong trade. paapeOS is opened from the home screen many times a day, the server restarts with each update, and every time the owner has to find and paste a 64-character token again. A longer `session_hours` does not help, since a restart still ends every session.

Typing a token is the second problem. A new browser, a television or a fresh terminal needs a token copied from somewhere, which tempts people to keep tokens in notes and chats. Phones and televisions solve this with the OAuth 2.0 device authorization grant ([RFC 8628](https://www.rfc-editor.org/rfc/rfc8628)): the new device shows a short code, and a person approves it from a device where they are already signed in.

paapeOS is still one binary with its own embedded database (redb, `[state] path`) and no identity provider. Identity is an API token, and a token can leave the configuration or change role at any time.

## Decision

**Sessions are records behind a port.** The core gains a `SessionStore` port. It is kept in the state database when `[state] path` is set, and in memory otherwise. A record holds only digests of its secrets (SHA-256; the secrets are 256 random bits) and the least metadata the Devices page needs:

- who signed in and with what role;
- what they proved it with (a fingerprint of the token's hash), and that credential's role at the time;
- a rough device label from the `User-Agent` (`Firefox · Android`);
- the device that approved it, if any;
- whether it is remembered;
- when it was created and last used, and when it ends.

Every write names the version it read, and the store refuses a stale one. A state file without the table gains it on open.

**Remembering is the person's choice, and only offered when it is true.** `/login` offers "Remember this device" only when the store survives a restart. Unticked, a session lasts `session_hours` from sign-in, as before. Ticked, it renews itself as it is used, and ends after `[auth] remember_idle_days` without use (30 by default) and after `remember_max_days` in any case (90 by default, at most 400, the longest a browser keeps a cookie). A remembered session's cookie has a `Max-Age` that follows the session's end. Any other session's cookie has none, so it goes when the browser closes; the server still ends the session after `session_hours`. With sessions in memory the page says that a session lasts `session_hours` or until the server restarts, and offers nothing more.

**A browser's secret rotates, tolerating tabs.** After 15 minutes of use, the next response carries a new secret. Until that secret comes back, the old one keeps working, so an answer lost on the way signs nobody out. Once the new one has been used, the old one is still accepted for 60 seconds, for requests already on their way from another tab or a slow network. A secret replaced earlier than that (up to 16 are remembered) means a copy is in other hands. The session is ended and the event audited as `session.use`, so whoever holds the copy, thief or owner, has to sign in again.

**A session is checked against its credential on every request.** It ends when its token leaves the configuration, is replaced by another with the same name, or changes role, as well as on sign-out, on revocation and on expiry. A session's role is never above its token's current role.

**A device signs in by being approved, not by typing a token.** The steps follow RFC 8628:

1. The device asks for a code (`POST /api/v1/device/code`, or "Sign in from another device" on `/login`). It gets a secret *device code*, a *user code* of eight consonants in two groups (`BCDF-GHJK`), the address to approve it, and a QR code of that address drawn as SVG on the server.
2. A person signed in with a browser enters or scans the code on `/device`. The page shows what asks, from which address, when, and the role it will get. Approving is a `POST` with a CSRF token, never a link. The role granted is at most the approver's own: an operator grants viewer or operator, a viewer only viewer. Granting operator needs the approver's token typed again in the form, so a copy of a browser's cookie alone grants viewer at most. For a browser, the approver chooses whether it is remembered; by default it is not, for a shared or borrowed computer.
3. The device polls `POST /api/v1/device/token` (`authorization_pending`, `slow_down`, `access_denied`, `expired_token`). It collects the grant once:
   - a browser gets a session, remembered when the approver chose so;
   - a program such as `paapeos login` gets a credential of its own (`paapeos_device_…`), sent as a bearer token. It does not rotate, lasts like a remembered session (or `session_hours` when sessions are in memory), and is listed and revoked with the others.

   If the session cannot be opened yet (the table is full, the store or the audit log fails), the grant is kept and the device is told to slow down.

A session opened this way records the session that approved it. When that session is found copied (a replaced secret came back) or is revoked, the sessions it approved end with it, and those they approved, each audited as `session.use`. Signing out is not a revocation: what a phone approved stays when the phone signs out.

The rules of the grant:

- A request lasts 10 minutes and works once. The user code alone is never enough: collecting the grant needs the device code.
- At most 16 requests wait at once, and at most 3 from one address. Each address may ask 5 times a minute, and each person may look up 10 codes a minute. A failed proof (the token typed again) counts as one, and past the limit every proof is refused, the right one too, until the minute is over.
- The address is the peer's, the one that opened the connection. `X-Forwarded-For` is read only when the peer is listed in `[server] trusted_proxies`, from the right, skipping those proxies: a client cannot choose where it is said to come from.
- Both codes are kept as digests and compared in constant time.
- Requests, approvals, denials and expiries are audited.
- Requests live in memory: a restart cancels them, and the device asks again.

**Devices page and API.** `/sessions` lists every session for an operator, and otherwise those signed in with the caller's own token that act with no more than the caller's role, so a device approved as viewer cannot revoke the operator sessions of the token that approved it. It marks this device, and offers "Sign out here" and "Revoke" for each other one. The same list is `GET /api/v1/sessions` and `DELETE /api/v1/sessions/{id}`, and on the command line `paapeos sessions list|revoke`. Opening, ending and revoking a session are audited. `paapeos logout`, and a new `paapeos login` on the same device, revoke the device credential the configuration file held, so a copy of the file stops working.

**Limits.** One token keeps at most 32 sessions: beyond it, its own least recently used one ends, audited as `session.evict`. With 1024 sessions open, a new one is refused rather than ending another token's. Signing in again in a browser that has a session ends that session, so no forgotten copy stays valid.

**Cookies and caches stay as ADR 4 and ADR 5 set them.** The session cookie is still `HttpOnly; Secure; SameSite=Strict`, and forms still carry the CSRF token. A response that replaces a secret is `no-store`. Renewal never happens on what the service worker keeps (`/offline`, `/sw.js`, the manifest, `/assets/`). No secret goes in a URL or in the log: the user code is in the approval link, but it is not a credential.

**Program clients are unchanged.** The command line, the terminal interface and MCP still send a bearer token. A device credential is only another kind of bearer token.

**Machines of the pool hold no session.** (Added in 0.10.0, when this record met the machine pool.) The pool's role `machine` ([ADR 10](0010-agent-protocol.md)) is a credential a machine gets by joining, and it ranks below viewer. "No higher than the approver's role" alone would let a person grant it, so the rule is stated outright: a session, a device credential and an approval are only ever for a person's role (viewer or operator), a machine opens no session, sees and revokes none, and neither looks up nor decides on a waiting device. The routes refuse it first (`/sessions`, `/device` and `/api/v1/sessions` need a person), and the use cases refuse it again. A bearer token that starts with `paapeos_device_` is only ever read as a device credential, never as a machine's.

## Threats

- **A stolen cookie** (malware on the device, a copied profile). It works until it is used from two places: the rotation then ends the session, at the latest about 15 minutes of use later. Until then, `/sessions` shows the device with its last use, and revoking it ends it at once. It cannot become a lasting credential: approving a new device as operator needs the token, and whatever the copy approved ends with the session it was copied from. `HttpOnly` keeps it from scripts, `Secure` from plain HTTP, and `SameSite=Strict` from other sites' requests. Only digests are stored, so a copy of the state file opens no session.
- **A replayed secret.** It is accepted only as the secret just replaced, within 60 seconds. After that it ends the session and is audited.
- **Concurrent tabs.** Several requests with the same secret are expected. Renewals are compare-and-swap writes, so only one new secret is handed out at a time, and the old secret stays valid for the grace window. A tab that misses the new cookie picks it up from the next answer.
- **A lost device.** Revoke it from any other device, or with `paapeos sessions revoke`. Removing or replacing the token it signed in with ends every session opened with that token. A remembered session also ends on its own after `remember_idle_days` without use.
- **Phishing the approval.** Someone may send the owner a code and hope they approve it. The approval page says plainly to approve only a sign-in started on a device in front of you that shows the same code. It shows where the request came from and the role it grants, needs an explicit `POST` with a CSRF token, and caps the role at the approver's.
- **Filling the tables.** A client that asks for codes again and again holds at most 3 of the 16 places, from its own address. A token that signs in again and again ends only its own oldest sessions, never another token's.
- **Guessing a user code.** There are 20⁸ codes (about 2.6 × 10¹⁰), at most 16 are valid at a time for 10 minutes, and lookups are limited per person and audited. Even a correct guess only shows the request: collecting it still needs the device code.

## Consequences

- On a phone, paapeOS stays signed in across restarts and updates for as long as it is used at least every `remember_idle_days`, and never more than `remember_max_days`.
- A new device or terminal signs in without a token being copied anywhere.
- The state file holds a sessions table. A 0.9.0 file opens unchanged and gains it.
- Each session writes to the state store at most about once a minute, to note its last use.
- Removing a token from the configuration now ends its sessions, and so do the device credentials it approved.
- `SameSite=Strict` stays. A link to paapeOS followed from another site (a chat, a mail) arrives without the cookie and shows the sign-in page. Opening paapeOS from the home screen, a bookmark or a scanned QR code is not affected.
- Device sign-in requests do not survive a restart, and a form loaded before a restart is refused once, because its CSRF key changes.

## Alternatives

- **A longer `session_hours` only.** It does not survive a restart, and a long session that never rotates is a long-lived bearer secret.
- **Signed, stateless cookies (a JWT or similar).** They cannot be listed or revoked one by one, and they make reuse undetectable. paapeOS already has a database.
- **Single sign-on with OpenID Connect.** It is the right answer when an identity provider exists, and it is planned for 0.10. It needs a provider that many installations do not run, and it would not remove the need for sessions that last on a phone. This model is ready for it: a session names its origin as an opaque string (a token fingerprint today, an issuer and subject then), and the store, the rotation, the Devices page and device approval do not depend on how someone proved who they are.
- **Approving devices with the user code alone, or by a link.** The first lets whoever reads the code over a shoulder take the session. The second lets a forged link approve a device. RFC 8628 rules out both.
- **Keeping pending device requests in the state store.** They last 10 minutes; keeping them in memory avoids writing secrets' digests that are about to expire, and a restart only means asking again.
