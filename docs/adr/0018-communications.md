# 18. One outbound port for messages, a durable outbox, channels as adapters

Date: 2026-12-16. Status: proposed. What an app tells one
person is in no log and in no message: [ADR 87](0087-the-screen-language-of-an-app.md), 3.4.

## Context

paapeOS has things to tell people: an alert that needs someone now, a
notice that can wait, the answer to something a person did (a sign-in
link), and a daily summary. Apps and modules must not each talk to a mail
server or a push service: every one would carry credentials, invent its own
retries, ignore quiet hours and fail differently. The event bus and the
notification centre (ADR 15) already say *what happened* and keep a
per-person list in the product; what is missing is getting a message *out*
(e-mail, a phone, another system) reliably, once, and safely.

The constraints:

- **Agnostic.** The core names no product or transport. A channel is an
  adapter behind a port.
- **Durable.** A message accepted is not lost by a restart, and a delivery
  that went is not sent again by one.
- **Hostile far ends.** A mail server, a push server or a webhook target can
  be slow, lie, flood, redirect or be pointed at the server's own network.
- **Secrets stay secret.** Credentials never live in the configuration text
  and never reach a log, an answer or an audit record.
- **Off by default.** A 0.9 or 0.10 installation without `[comms]` behaves
  the same.

## Decision

1. **A message** (`paapeos_core::comms::Message`) has a kind (`alert`,
   `notice`, `transactional`, `digest`), a priority (`low` to `urgent`), a
   recipient (a user of paapeOS, whose addresses `[comms.users.<name>]`
   lists, or one e-mail address), a one-line subject, a plain text body, an
   optional HTML body and an optional deduplication key. It is checked in
   the core before anything stores or sends it: no control character in the
   subject, user names and addresses of a strict grammar, bounded sizes.

2. **One narrow function.** `Comms::publish(source, message)` in
   `paapeos-app` is the one function the rest of paapeOS calls to send
   anything. It routes the message by the policy and writes it to the
   outbox with one delivery per channel in one transaction. Operators reach
   it through `Comms::send` (audited); the event bus reaches it through
   `EventRelay`, a subscriber of the bus that turns the events of
   `[[comms.events]]` rules into messages; a transactional message (a
   sign-in link) calls it directly. Nothing else talks to a channel.

3. **Policy is configuration**, decided by pure functions of the core:
   `[[comms.routes]]` map kinds and a lowest priority to channels (a
   message goes to every channel of every route that matches it);
   `[comms.quiet_hours]` holds what can wait until they end (transactional
   messages and those at `bypass_priority`, `urgent` by default, are never
   held); `[comms.rate_limit]` lets at most `per_recipient` deliveries reach
   one address on one channel in any window (30 an hour by default) and
   holds the rest; a route with `digest = true`, and every message of kind
   `digest`, is collected and sent as one message per channel and address
   at `[comms.digest]` time (08:00 UTC daily by default); `[comms.retry]`
   tries a deferred delivery again with exponential backoff and jitter
   (8 attempts from 30 seconds up to an hour by default). Once a channel
   cannot be reached (`unreachable` or `timeout`), the rest of its due
   deliveries are held for `base_seconds` without an attempt, so one dead
   server does not keep the other channels waiting a timeout per message.

4. **Channels are adapters behind one port**, `paapeos_core::ports::Channel`.
   `paapeos-providers::comms` has three: `smtp` (pure Rust, rustls,
   `STARTTLS` that is required and never skipped, or implicit TLS),
   `push` (an ntfy-style JSON `POST`) and `webhook` (a JSON `POST` signed
   with HMAC-SHA256). The fourth, `centre`, is the existing notification
   centre (ADR 15): a message for a user becomes a notification of the new
   event kind `message`, written in the same transaction that marks its
   delivery delivered. There is no second list. That notification takes its
   number from the event log's sequence, so it is unique and sorts with the
   person's other notifications, but no event is appended: a message for
   one person never reaches the event log or its streams. Each channel
   reports `delivered`, `deferred` (may work later) or `failed` (never
   will), with a typed reason (`unreachable`, `timeout`, `tls`, `auth`,
   `rejected`, `recipient_rejected`, `throttled`, `policy`, `protocol`,
   `invalid`, `interrupted`, `held`).

5. **A durable outbox** in the store (`OutboxStore`, redb or memory, the
   same records over the same table layer as the pool). Enqueueing writes a
   message and all its deliveries, or nothing. Every change of a delivery
   is a compare-and-swap on its version. A message with the same recipient
   and deduplication key as one written within `dedup_seconds` (a day by
   default) is not written again.

6. **Never twice after a restart.** Delivering is split in two:
   `prepare` does everything short of the hand-over (connect, TLS,
   authentication, `MAIL FROM`, `RCPT TO`, `DATA` and the data itself, or
   building and checking the HTTP request); then the delivery is marked
   `sending` *and that mark is committed*; only then `commit` hands it over
   (the final dot of the mail, the one HTTP request). A restart that finds a
   delivery `sending` cannot know whether the hand-over happened, so it
   makes it `uncertain`, audits it, and never sends it again on its own; an
   operator decides (`POST /api/v1/comms/outbox/{id}/retry`). A far end that
   took the hand-over but did not answer (a timeout after the request, no
   reply to the final dot) is `interrupted`, which is uncertain too. Only a
   channel whose hand-over is in the store's own transaction (the centre)
   is sent again, because it cannot list a message twice. Every attempt of
   one delivery carries the same identity (`Message-ID:
   <paapeos.<delivery>@<domain>>`, `X-Paapeos-Delivery`, `Idempotency-Key`),
   so a far end can drop a copy an operator chose to send.

7. **After the last attempt a delivery is dead**: kept, audited, and sent
   again only by an operator. A permanent failure is dead at once.

8. **API, CLI and MCP.** `/api/v1/comms/channels` and
   `/api/v1/comms/outbox` for readers (subjects only for operators), and
   `/api/v1/comms/send`, `/api/v1/comms/test` and
   `/api/v1/comms/outbox/{id}/retry` for operators; the same as
   `paapeos comms` and as the MCP tools `comms_channels`, `comms_outbox`,
   `comms_send`, `comms_test`, `comms_retry`. Every operator action is
   audited: a refusal once, then `requested` before anything changes and
   its result. The terminal interface has no comms screen yet (a gap, in
   the parity table).

9. **`[comms]` is off by default** and checked by `paaped --check`, which
   also builds every channel: it reads the secret files and checks the
   targets, so a mistake stops the start rather than the first alert.

### Threat model

| Threat | Where | What stops it |
|---|---|---|
| Header injection (a `Bcc:` or a second `RCPT TO` smuggled in a subject, name or address) | SMTP | The core refuses a control character in a subject and accepts only plain `local@domain` addresses and simple user names; the MIME builder encodes any header text that is not printable ASCII as RFC 2047 words and replaces control characters again; bodies are base64, so no line of the data can start with a dot or a header. The SMTP channel checks the address again before it speaks. |
| `STARTTLS` stripping or injection | SMTP | With `tls = "starttls"`, a server that does not offer it fails the delivery (`tls`): the channel never falls back to clear text. Bytes the server sends after agreeing to `STARTTLS` and before the handshake end the conversation. A password is never sent without TLS: `tls = "none"` with credentials is refused at `--check`. |
| SSRF through a webhook or push URL | HTTP channels | `https` only (`allow_http` to allow `http`), no credentials in the URL, a literal address checked as written, and every name resolved through a resolver that drops private, loopback, link-local (cloud metadata), unique-local, shared, reserved, documentation and multicast addresses, IPv4 inside IPv6 included, at the moment of the connection, so DNS rebinding cannot reach them. `allow_private = true` is the owner's explicit choice for a target on their own network. No redirect is followed (a redirect fails as `policy`), and the environment's proxy settings are ignored, so the address checked is the address connected to. |
| A hostile far end (slow, flooding, lying, forging log lines) | every channel | A time limit on every read and a deadline on the whole SMTP conversation; at most 2 KiB per line and 64 lines per SMTP reply; at most 64 KiB of an HTTP answer read; what a far end says is kept only as a detail of at most 300 bytes with control characters replaced, so it cannot forge a log line or a terminal escape. |
| Secrets in logs, answers or the configuration | everywhere | Credentials come only from files (`password_file`, `token_file`, `secret_file`); a key such as `password` or `token` in a channel's table is refused. They are held in a type whose `Debug` prints `[hidden]`, sent only on the wire (an HTTP `Authorization` header marked sensitive), never in an outcome, an answer, the audit log or a channel's `target` (which shows only a URL's scheme, host and port, since many services carry a token in the path or the query; what a failed attempt says is cut the same way). The audit log records the kind and recipient of a message, never its subject or text, and viewers do not see subjects. |
| Mail loops and storms | SMTP, policy | Every mail says `Auto-Submitted: auto-generated` and `X-Auto-Response-Suppress: All`, so autoresponders stay silent (RFC 3834); paapeOS never reads mail, so a reply cannot trigger a message; the rate limit caps what one address gets, deduplication keys drop repeats (the event relay keys each message by its event and rule), and digests fold the rest. |
| A forged webhook | webhook receiver | `X-Paapeos-Signature: v1=<hex>` is HMAC-SHA256 with a secret of at least 16 characters over `<timestamp>.<body>`, with `X-Paapeos-Timestamp`, so a receiver can check both the sender and the age. |
| An app sending what it may not | event relay | An app's events become messages only while the app is enabled, granted `notify`, and declares the event `notify = "opt_in"`: the centre's rule, read when the relay reads the event. What an app wrote is cleaned of control characters and cut before it becomes a subject or a text. |
| A viewer sending | API, MCP | Only an operator sends, tests or retries; a viewer's attempt is refused and audited. Every caller gets 10 of these a minute, refusals included, and only the first attempt over that is audited, so a flood fills neither the audit log nor the outbox. MCP tools that send need a bearer token, never a browser session. |

## Consequences

- Apps and modules get e-mail, push, webhooks and in-product notification
  by handing over one value; policy (who gets what, when, how often) is the
  owner's, in one place.
- A delivery is at most once by itself, and at least once only by an
  operator's choice: a server that dies in the instant of a hand-over leaves
  an `uncertain` delivery that waits for a person. That is the price of
  never sending twice on its own, and the alternative (sending again)
  would duplicate alerts and sign-in links.
- The outbox keeps every message and delivery; there is no pruning yet, so
  a busy server's state file grows with what it sent. A retention setting
  is future work.
- A rule that sends an app's events evaluates the app's permission when the
  relay reads the event, so events read again from an older cursor are
  judged by the permission then; their deduplication keys stop a second
  send of what was already sent.
- The SMTP channel uses rustls with the `ring` provider, which rustls marks
  deprecated for its lack of post-quantum key exchange; the alternative
  (`aws-lc`) would add a C toolchain to every build. Revisit when `ring`
  gains it or the build can afford `aws-lc`.
- Adding a channel is a new adapter in `paapeos-providers::comms` and one
  name in `build`; the core and the use case do not change.

## Alternatives

- **Each app talks to its own mail server.** Every app would carry
  credentials, retries and policy, and none could be audited in one place.
- **A second, comms-only notification list.** It would duplicate the
  centre that exists (ADR 15) and split a person's notifications in two.
- **Appending each message to the event log** so the centre delivers it as
  any event. A transactional message (a sign-in link) would reach every
  reader of the event stream; writing the notification directly, under its
  own sequence number, keeps it to its one recipient.
- **Sending again whatever was `sending` at a restart** (at least once).
  Simpler, and it would duplicate a delivery every time the server died at
  the wrong moment; an operator's retry gives the same result on purpose.
- **An SMTP library (`lettre`).** It does not let the caller stop before
  the final dot, which the restart rule needs, and its errors are not the
  typed reasons the outbox records; the client needed is small and is
  tested against hostile servers.
- **An external queue (a broker).** paapeOS keeps its state in one embedded
  store on purpose; a broker would be one more service to run for a homelab.

## Defaults chosen without asking

These were chosen as the recommended default while building this record,
and are the owner's to change in the configuration: quiet hours bypassed at
`urgent`; a rate limit of 30 deliveries an hour per address and channel;
digests daily at 08:00 UTC; 8 attempts from 30 seconds to an hour;
deduplication for a day; a channel timeout of 30 seconds for SMTP and 10 for
HTTP; a webhook secret of at least 16 characters; `https` and public
addresses only unless allowed.
