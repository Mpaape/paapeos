# Communications

The communications layer ([ADR 18](../adr/0018-communications.md)): what a
message is, how a delivery moves, what each channel sends and reports.
The configuration keys are in [configuration](configuration.md#comms), the
routes in [the HTTP API](api.md#communications), the commands in
[the command line](cli.md).

## A message

| Field | Type | Rule |
|---|---|---|
| `kind` | string | `alert`, `notice`, `transactional` or `digest`. |
| `priority` | string | `low`, `normal` (default), `high` or `urgent`. |
| `recipient` | object | `{"user": "<name>"}` (a user of paapeOS, whose addresses `[comms.users.<name>]` lists) or `{"address": "<e-mail>"}`. A user name is 1 to 64 letters, digits and `- _ .`; an address is a plain `local@domain`, ASCII, without quotes, spaces, `<>` or commas. |
| `subject` | string | One line of 1 to 200 characters, without any control character. |
| `text` | string | The plain text, at most 64 KiB, no control characters but line breaks and tabs. Every channel sends it. |
| `html` | string | Optional, at most 256 KiB; only e-mail shows it, as an alternative to the text. |
| `dedup_key` | string | Optional, 1 to 128 letters, digits and `. _ - : / @`. A second message with the same recipient and key within `dedup_seconds` is not sent. |

```json
{
  "kind": "alert",
  "priority": "high",
  "recipient": { "user": "ana" },
  "subject": "Disk almost full on node-1",
  "text": "92% used on /var.",
  "dedup_key": "disk/node-1"
}
```

## Where it goes

Every `[[comms.routes]]` entry whose `kinds` hold the message's kind (or is
empty) and whose `min_priority` is at or below its priority adds its
channels; each channel once. A route with `digest = true`, and every message
of kind `digest`, collects the message for the next digest, unless another
matching route sends it at once.

Each channel needs an address of its own kind:

| Adapter | Address | From |
|---|---|---|
| `smtp` | an e-mail address | the recipient's address, or the user's `email` |
| `push` | a topic | the user's `push_topic`, or the channel's `topic` |
| `webhook` | none (one fixed URL) | the recipient is sent in the body |
| `centre` | a user of paapeOS | the recipient must be a user |

A channel that cannot reach the recipient is skipped and named in the
answer's `skipped`; when no channel can, the message is refused as
`unroutable`.

## A delivery

One message on one channel. Its states:

| State | Meaning |
|---|---|
| `pending` | Waiting for `due_at`: new, held by quiet hours, the rate limit or a channel that could not be reached a moment ago (`last` says which), or deferred until its next attempt. |
| `batched` | Collected for the digest that goes at `due_at`. |
| `sending` | Handed to the channel; the outcome is not recorded yet. |
| `delivered` | The far end took it. |
| `uncertain` | The server stopped, or the far end went silent, during the hand-over: it may or may not have gone. Only an operator sends it again. |
| `dead` | It failed for good, or was deferred on its last attempt. Only an operator sends it again. |
| `merged` | It went out inside a digest, the delivery `merged_into`. |

Each attempt ends with an outcome: `delivered`, `deferred` (with
`retry_after` when the far end said) or `failed`, and a reason:

| Reason | Meaning |
|---|---|
| `unreachable` | The far end could not be reached (name, connection). |
| `timeout` | It took too long. |
| `tls` | TLS could not be set up, or `STARTTLS` was required and not offered. |
| `auth` | The far end refused the credentials. |
| `rejected` | The far end refused the message. |
| `recipient_rejected` | The far end refused the recipient. |
| `throttled` | The far end asked to slow down (`421`, `45x`, HTTP `429` or `503`). |
| `policy` | paapeOS refused: a private target, a redirect, a recipient the channel cannot reach. |
| `protocol` | The far end did not speak the protocol (garbage, a line or reply too long, data injected after `STARTTLS`). |
| `invalid` | The message cannot be expressed on this channel. |
| `interrupted` | The hand-over may have happened; the delivery becomes `uncertain`. |
| `held` | Quiet hours, the rate limit, or its channel could not be reached a moment ago (held for `[comms.retry] base_seconds`); nothing was tried. |

A `deferred` outcome is tried again after `base_seconds × 2^(attempt−1)`,
at most `max_seconds`, cut by jitter to between half and all of it, and at
least `retry_after`; after `attempts` attempts the delivery is `dead`. A
`failed` outcome is `dead` at once. A dead or uncertain delivery that an
operator sends again starts its attempts from zero.

## What each channel sends

### `smtp`

`EHLO`, `STARTTLS` (required with `tls = "starttls"`) or TLS from the first
byte (`tls = "implicit"`), `AUTH PLAIN` or `AUTH LOGIN` when a username is
set, `MAIL FROM`, `RCPT TO`, `DATA`. The mail carries `Date`, `From`, `To`,
`Subject` (RFC 2047 when not plain ASCII), `Message-ID:
<paapeos.<delivery>@<from domain>>` (the same on every attempt),
`Auto-Submitted: auto-generated`, `X-Auto-Response-Suppress: All`,
`X-Paapeos-Kind`, `X-Paapeos-Priority`, and a base64 body: `text/plain`, or
`multipart/alternative` with the HTML.

### `push`

`POST <url>` with `Content-Type: application/json`, `X-Paapeos-Delivery:
<delivery>`, `Authorization: Bearer <token>` when `token_file` is set, and:

```json
{ "topic": "ana-phone", "title": "Disk almost full on node-1", "message": "92% used on /var.", "priority": 4, "tags": ["alert"] }
```

`priority` is 2, 3, 4 or 5 for `low`, `normal`, `high`, `urgent`.

### `webhook`

`POST <url>` with:

| Header | Value |
|---|---|
| `Content-Type` | `application/json` |
| `X-Paapeos-Delivery` | the delivery's number, the same on every attempt |
| `Idempotency-Key` | `paapeos-<delivery>` |
| `X-Paapeos-Timestamp` | unix seconds when it was signed |
| `X-Paapeos-Signature` | `v1=` and the hex HMAC-SHA256, keyed with the secret file, of `<timestamp>.<body>` |

```json
{
  "delivery": 12, "message": 7, "attempt": 1,
  "kind": "alert", "priority": "high", "recipient": "user:ana",
  "subject": "Disk almost full on node-1", "text": "92% used on /var.", "html": null,
  "source": "monitoring", "created_at": "2026-12-16T10:00:00Z"
}
```

A `2xx` answer is delivered; `3xx` failed (`policy`: redirects are never
followed); `401` and `403` failed (`auth`); `408` and `5xx` deferred;
`429` and `503` deferred (`throttled`, with `Retry-After`); any other `4xx`
failed. At most 64 KiB of an answer is read.

### `centre`

A notification of kind `message` in the recipient's notification centre
(`GET /api/v1/notifications`), with `message_kind`, `priority`, `subject`,
`text`, `source`, `delivery` and, when the message is about one, the `place` it
leads to. It is written in the transaction that marks
the delivery delivered, so it is listed once, also across a restart.

## The place of a message

A message may name a place inside paapeOS (`place`, one of the
[places](blocks.md#target) of a screen). The `centre` channel keeps it, and the
notification opens it. Every other channel writes its address on a line of its
own under the text, when `[server] public_url` is set and the place has a page.

## Events into messages

Each `[[comms.events]]` rule turns every event of its `topics` into a
message of its `kind` and `priority` to each of `to`. The subject and text
say what happened, in the server's language (`[server] default_lang`); an app's
own text is cleaned and cut. An app's events
(`app:<id>`) give messages only while the app is enabled, granted `notify`,
and declares the event `notify = "opt_in"`. The relay starts at the end of
the event log the first time it runs, and keys each message by its event and
rule, so reading an event again does not send it twice.

For `health_changed` and `attention_changed` the rule's `priority` is the
loudest it gets ([ADR 63](../adr/0063-what-is-told-without-being-looked-at.md)):

| State | Kind | Priority |
|---|---|---|
| down, or began and is down | the rule's | the rule's |
| degraded, or began and is degraded | the rule's | one step below the rule's |
| up, unknown, or over | `notice` | `low` |

What is up again, or over, goes through its own routes and through those that
took the message that it stopped: whoever was told of an alert is told that it
passed. A recipient is told once of one failure, also when a service, its check
and an alert tell it, and that it is over when all of them are. The moments in
these messages are on the server's clock, with how far it is from UTC.

With rules of [`[access]`](configuration.md#access), a user is sent only what
they are granted to know of, and an address nothing about what has a rule
([which events](../how-to/follow-events-and-notifications.md#what-the-rules-of-access-leave-out)).

## Audit

| Action | Actor | Target |
|---|---|---|
| `comms.send` | the operator | `<kind> message to <recipient>` |
| `comms.test` | the operator | `channel <name> to <recipient>` |
| `comms.retry` | the operator | `delivery <id>` |
| `comms.delivery` | `comms` | `delivery <id> on <channel>`: a delivery that became dead or uncertain, with why |

Never a subject or a text.
